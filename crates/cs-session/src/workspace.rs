//! The session folder as a file browser and editor: list a folder, save a
//! file, create, rename or move, delete (to the Trash), upload, and search
//! file names and contents. Viewing a file is [`crate::files::view`].
//!
//! Everything stays inside the session folder (the root): a path is resolved
//! (`..` and symlinks) before it's used and refused if it lands outside, so
//! the phone can't reach the rest of the Mac through these calls. Git's own
//! folder is never listed or changed.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::Serialize;

use crate::files::{self, MAX_TEXT};

/// A folder lists at most this many entries.
const MAX_ENTRIES: usize = 5000;
/// An upload or a save is at most this large (the phone link carries 16 MB
/// frames; base64 adds a third).
pub const MAX_UPLOAD: usize = 10 * 1024 * 1024;
/// Search stops after this many results, or after `SEARCH_TIME`.
const MAX_NAME_HITS: usize = 200;
const MAX_MATCHES: usize = 1000;
const MAX_MATCHES_PER_FILE: usize = 50;
const SEARCH_TIME: Duration = Duration::from_secs(5);
/// Larger files aren't searched.
const MAX_SEARCH_FILE: u64 = 2 * 1024 * 1024;
/// A search result's line is cut to about this many characters.
const PREVIEW: usize = 200;
/// Never listed: git's own folder and Finder's.
const HIDDEN: [&str; 2] = [".git", ".DS_Store"];

/// The session folder, symlinks resolved.
pub fn root_of(cwd: &Path) -> Result<PathBuf> {
    cwd.canonicalize()
        .with_context(|| format!("the session folder {} isn't there", cwd.display()))
}

/// `path` (absolute, or relative to the root) with `.` and `..` resolved by name.
fn absolute(root: &Path, path: &str) -> Result<PathBuf> {
    if path.trim().is_empty() {
        bail!("no path");
    }
    let p = Path::new(path);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    };
    let mut clean = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other),
        }
    }
    Ok(clean)
}

/// `p` with symlinks followed: its deepest existing ancestor resolved, plus
/// the parts that don't exist yet. A dangling symlink on the way is refused:
/// writing through it would create its target, wherever that is.
fn real_path(p: &Path) -> Result<PathBuf> {
    let mut rest = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(real) = cur.canonicalize() {
            return Ok(rest.iter().rev().fold(real, |acc, name| acc.join(name)));
        }
        if cur.symlink_metadata().is_ok() {
            bail!("{} is a link to something that isn't there", cur.display());
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent;
            }
            _ => return Ok(p.to_path_buf()),
        }
    }
}

fn outside(path: &str) -> anyhow::Error {
    anyhow::anyhow!("{path} is outside this session's folder")
}

/// Where `path` really is (symlinks followed); refused unless inside `root`.
/// It needn't exist yet.
pub fn resolve(root: &Path, path: &str) -> Result<PathBuf> {
    let real = real_path(&absolute(root, path)?)?;
    if !real.starts_with(root) {
        return Err(outside(path));
    }
    Ok(real)
}

/// The entry itself, for renaming and deleting: a symlink is the link, not
/// what it points to. Never the root.
fn resolve_entry(root: &Path, path: &str) -> Result<PathBuf> {
    let p = absolute(root, path)?;
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return Err(outside(path));
    };
    let real = real_path(parent)?.join(name);
    if !real.starts_with(root) || real == root {
        return Err(outside(path));
    }
    Ok(real)
}

/// Whether `path` is in git's own folder: its hooks and config can run
/// commands (and hold credentials), so it's never listed, read or changed.
pub fn in_git_dir(root: &Path, path: &Path) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components().any(|c| c.as_os_str() == ".git")
}

fn changeable(root: &Path, path: &Path) -> Result<()> {
    if in_git_dir(root, path) {
        bail!("files inside .git can't be changed here");
    }
    Ok(())
}

/// Relative to the root, as shown to the person (`.` for the root itself).
pub fn display(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => crate::files::slashed(rel),
        _ => ".".into(),
    }
}

/// Identifies a file's contents, to notice when it changed since it was
/// opened: a hash of the bytes (so a rewrite with the same text is no
/// change), or for large files their size and modification time.
pub fn version_of(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() <= MAX_TEXT as u64 {
        let bytes = fs::read(path).ok()?;
        return Some(format!("h{:016x}", fnv1a(&bytes)));
    }
    let at = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(format!("m{at}-{}", meta.len()))
}

/// FNV-1a: stable across builds, unlike std's hasher, since a phone keeps
/// versions with its unsaved drafts.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    /// A symlink (`dir`, `size` describe what it points to).
    pub link: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
    /// Files: git's two-letter status when changed.
    pub git: Option<String>,
    /// Folders: something inside has changes.
    pub changed: bool,
    /// Git ignores it (build output, dependencies, local settings).
    pub ignored: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    pub path: String,
    pub display: String,
    pub entries: Vec<Entry>,
    /// Entries not listed (past `MAX_ENTRIES`).
    pub more: usize,
}

/// One folder (the root when `path` is empty), folders first.
pub fn list(cwd: &Path, path: &str) -> Result<Listing> {
    let root = root_of(cwd)?;
    let dir = if path.trim().is_empty() {
        root.clone()
    } else {
        resolve(&root, path)?
    };
    if in_git_dir(&root, &dir) {
        bail!("git's own folder isn't shown here");
    }
    if !dir.is_dir() {
        bail!("{} isn't a folder", display(&root, &dir));
    }
    let mut entries = Vec::new();
    let mut more = 0;
    for item in
        fs::read_dir(&dir).with_context(|| format!("can't open {}", display(&root, &dir)))?
    {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        if HIDDEN.contains(&name.as_str()) {
            continue;
        }
        if entries.len() >= MAX_ENTRIES {
            more += 1;
            continue;
        }
        let link = item.file_type().is_ok_and(|t| t.is_symlink());
        let meta = fs::metadata(item.path()).or_else(|_| item.metadata());
        let (is_dir, size, modified) = match &meta {
            Ok(m) => (
                m.is_dir(),
                if m.is_dir() { 0 } else { m.len() },
                m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64),
            ),
            Err(_) => (false, 0, 0),
        };
        entries.push(Entry {
            name,
            path: item.path().display().to_string(),
            dir: is_dir,
            link,
            size,
            modified,
            git: None,
            changed: false,
            ignored: false,
        });
    }
    add_git(&dir, &mut entries);
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| natural(&a.name, &b.name)));
    Ok(Listing {
        path: dir.display().to_string(),
        display: display(&root, &dir),
        entries,
        more,
    })
}

/// Names in the order a person expects: case aside, and `file2` before `file10`.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, part)) if *d == digit => part.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    let (pa, pb) = (parts(a), parts(b));
    for (x, y) in pa.iter().zip(&pb) {
        let ord = match (x, y) {
            ((true, n), (true, m)) => {
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                n.len().cmp(&m.len()).then_with(|| n.cmp(m))
            }
            ((_, s), (_, t)) => s.to_lowercase().cmp(&t.to_lowercase()),
        };
        if ord.is_ne() {
            return ord;
        }
    }
    pa.len().cmp(&pb.len()).then_with(|| a.cmp(b))
}

/// `git status` of a whole repository (with ignored paths), kept this long
/// so the folders listed in one refresh share it. Changes made here forget it.
const STATUS_FOR: Duration = Duration::from_millis(750);

type Status = Arc<HashMap<String, String>>;

fn statuses() -> &'static Mutex<HashMap<PathBuf, (Instant, Status)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, Status)>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Forget cached git state: files changed here.
fn forget_status() {
    statuses().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Path (relative to the repository, folders without a trailing `/`) → git's
/// two-letter status, `!!` for ignored.
fn repo_status(repo: &Path) -> Option<Status> {
    let mut cache = statuses().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, s)) = cache.get(repo)
        && at.elapsed() < STATUS_FOR
    {
        return Some(s.clone());
    }
    let out = files::git(
        repo,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
        ],
        &[],
    )?;
    let mut status = HashMap::new();
    let mut parts = out.split(|b| *b == 0).filter(|e| !e.is_empty());
    while let Some(entry) = parts.next() {
        let entry = String::from_utf8_lossy(entry);
        if entry.len() < 4 {
            continue;
        }
        let (code, path) = entry.split_at(3);
        let code = code[..2].to_string();
        if code.starts_with('R') || code.starts_with('C') {
            parts.next();
        }
        status.insert(path.trim_end_matches('/').to_string(), code);
    }
    let status = Arc::new(status);
    cache.insert(repo.to_path_buf(), (Instant::now(), status.clone()));
    Some(status)
}

/// Git's view of a folder's entries.
fn add_git(dir: &Path, entries: &mut [Entry]) {
    let Some(repo) = files::repo_of(&dir.join("x")) else {
        return;
    };
    let Some(status) = repo_status(&repo) else {
        return;
    };
    let dir_rel = files::rel_in(&repo, dir).unwrap_or_default();
    // Inside an ignored folder everything is ignored (git lists only the folder).
    let all_ignored = Path::new(&dir_rel).ancestors().any(|a| {
        !a.as_os_str().is_empty()
            && status
                .get(&a.display().to_string())
                .is_some_and(|c| c == "!!")
    });
    // Folders with changes somewhere inside (an untracked folder is listed whole).
    let mut changed: HashSet<&str> = HashSet::new();
    for (path, code) in status.iter() {
        if code == "!!" {
            continue;
        }
        changed.insert(path.as_str());
        let mut p = path.as_str();
        while let Some(i) = p.rfind('/') {
            p = &p[..i];
            if !changed.insert(p) {
                break;
            }
        }
    }
    for e in entries.iter_mut() {
        let rel = if dir_rel.is_empty() {
            e.name.clone()
        } else {
            format!("{dir_rel}/{}", e.name)
        };
        match status.get(&rel).map(String::as_str) {
            Some("!!") => e.ignored = true,
            Some(code) if !e.dir => e.git = Some(code.to_string()),
            _ => {}
        }
        e.ignored |= all_ignored;
        e.changed = e.dir && !e.ignored && changed.contains(rel.as_str());
    }
}

/// What a save did: `saved`, or why not (`conflict`: the file `changed`
/// since it was opened, was `deleted`, or a new file `exists`), with the
/// version on disk now.
#[derive(Debug, Clone, Serialize)]
pub struct Saved {
    pub saved: bool,
    pub conflict: Option<&'static str>,
    pub version: Option<String>,
}

/// Save `text` to `path`. `base` is the version it was opened at (none for
/// a new file); if the file has changed since, nothing is written unless
/// `force`. The write is atomic: a crash leaves the old file or the new one.
pub fn save(cwd: &Path, path: &str, text: &str, base: Option<&str>, force: bool) -> Result<Saved> {
    let root = root_of(cwd)?;
    let p = resolve(&root, path)?;
    changeable(&root, &p)?;
    if text.len() > MAX_UPLOAD {
        bail!(
            "too large to save from here ({} MB at most)",
            MAX_UPLOAD >> 20
        );
    }
    if p.is_dir() {
        bail!("{} is a folder", display(&root, &p));
    }
    if fs::metadata(&p).is_ok_and(|m| m.permissions().readonly()) {
        bail!("{} is read-only", display(&root, &p));
    }
    let now = version_of(&p);
    if !force {
        let conflict = match (base, &now) {
            (Some(b), Some(n)) if b != n => Some("changed"),
            (Some(_), None) => Some("deleted"),
            (None, Some(_)) => Some("exists"),
            _ => None,
        };
        if conflict.is_some() {
            return Ok(Saved {
                saved: false,
                conflict,
                version: now,
            });
        }
    }
    write_file(&p, text.as_bytes())?;
    Ok(Saved {
        saved: true,
        conflict: None,
        version: version_of(&p),
    })
}

/// Write through a temporary file renamed over the old one, keeping its
/// permissions. A file with other hard links is written in place, so they
/// all keep seeing it.
fn write_file(p: &Path, bytes: &[u8]) -> Result<()> {
    forget_status();
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    }
    let meta = fs::metadata(p).ok();
    if meta.as_ref().is_some_and(|m| hard_links(m) > 1) {
        return fs::write(p, bytes).with_context(|| format!("can't write {name}"));
    }
    let tmp = p.with_file_name(format!(
        ".{name}.cs-{}.tmp",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    let written = (|| -> std::io::Result<()> {
        let mut f = fs::File::create_new(&tmp)?;
        f.write_all(bytes)?;
        if let Some(m) = &meta {
            fs::set_permissions(&tmp, m.permissions())?;
        }
        f.sync_all()?;
        fs::rename(&tmp, p)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("can't write {name}"))
}

#[cfg(unix)]
fn hard_links(m: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(m)
}

#[cfg(not(unix))]
fn hard_links(_: &fs::Metadata) -> u64 {
    1
}

/// Whether two paths are the same file (on a case-insensitive disk,
/// `a.txt` and `A.txt` are).
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// A new empty file or folder (and the folders above it). Never replaces anything.
pub fn create(cwd: &Path, path: &str, dir: bool) -> Result<String> {
    let root = root_of(cwd)?;
    let p = resolve(&root, path)?;
    changeable(&root, &p)?;
    let shown = display(&root, &p);
    if exists(&p) {
        bail!("{shown} already exists");
    }
    forget_status();
    if dir {
        fs::create_dir_all(&p).with_context(|| format!("can't create {shown}"))?;
    } else {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).with_context(|| format!("can't create {shown}"))?;
        }
        fs::File::create_new(&p).with_context(|| format!("can't create {shown}"))?;
    }
    Ok(p.display().to_string())
}

/// Rename or move `from` to `to` (folders above `to` are made). Never
/// replaces another file, but a change of case only is a rename.
pub fn rename(cwd: &Path, from: &str, to: &str) -> Result<String> {
    let root = root_of(cwd)?;
    let (src, dst) = (resolve_entry(&root, from)?, resolve_entry(&root, to)?);
    changeable(&root, &src)?;
    changeable(&root, &dst)?;
    if !exists(&src) {
        bail!("{} isn't there any more", display(&root, &src));
    }
    if src == dst {
        return Ok(dst.display().to_string());
    }
    // On a case-insensitive disk `a.txt` → `A.txt` lands on itself; anything
    // else there (a hard link of it too) is another name, never replaced.
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let case_only = src.parent() == dst.parent() && lower(&src) == lower(&dst);
    if exists(&dst) && !(case_only && same_file(&src, &dst)) {
        bail!("{} already exists", display(&root, &dst));
    }
    if dst.starts_with(&src) {
        bail!("a folder can't be moved into itself");
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    forget_status();
    fs::rename(&src, &dst).with_context(|| {
        format!(
            "can't move {} to {}",
            display(&root, &src),
            display(&root, &dst)
        )
    })?;
    Ok(dst.display().to_string())
}

/// Delete files and folders: to the Trash, so they can be put back, or
/// for good when `permanent` (for a disk without a Trash).
pub fn delete(cwd: &Path, paths: &[String], permanent: bool) -> Result<()> {
    let root = root_of(cwd)?;
    let mut targets = Vec::new();
    for path in paths {
        let p = resolve_entry(&root, path)?;
        changeable(&root, &p)?;
        if !exists(&p) {
            continue; // already gone
        }
        targets.push(p);
    }
    // Something inside a folder being deleted goes with it.
    let all = targets.clone();
    targets.retain(|t| !all.iter().any(|o| o != t && t.starts_with(o)));
    targets.dedup();
    if targets.is_empty() {
        return Ok(());
    }
    forget_status();
    if permanent {
        for p in &targets {
            let gone = if p.is_dir() && !p.is_symlink() {
                fs::remove_dir_all(p)
            } else {
                fs::remove_file(p)
            };
            gone.with_context(|| format!("can't delete {}", display(&root, p)))?;
        }
        return Ok(());
    }
    to_trash(&targets)
}

#[cfg(target_os = "macos")]
fn to_trash(paths: &[PathBuf]) -> Result<()> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    // The file manager API: no Finder automation prompt.
    let mut ctx = trash::TrashContext::default();
    ctx.set_delete_method(DeleteMethod::NsFileManager);
    ctx.delete_all(paths)
        .map_err(|e| anyhow::anyhow!("couldn't move it to the Trash: {e}"))
}

#[cfg(all(
    not(target_os = "macos"),
    not(target_os = "android"),
    not(target_os = "ios")
))]
fn to_trash(paths: &[PathBuf]) -> Result<()> {
    trash::delete_all(paths).map_err(|e| anyhow::anyhow!("couldn't move it to the Trash: {e}"))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn to_trash(_: &[PathBuf]) -> Result<()> {
    bail!("there's no Trash on this device")
}

/// What became of an upload: where it was saved, or `conflict` when a file
/// of that name is there and the person hasn't said what to do.
#[derive(Debug, Clone, Serialize)]
pub struct Uploaded {
    pub path: Option<String>,
    pub conflict: bool,
}

/// What to do when the name is taken: `ask` (nothing is written), `replace`,
/// or `keep_both` (the new one gets a free name, `report 2.pdf`).
fn place(p: PathBuf, on_conflict: &str) -> Result<Option<PathBuf>> {
    if !exists(&p) {
        return Ok(Some(p));
    }
    match on_conflict {
        "replace" if p.is_dir() => bail!(
            "a folder named {} is there",
            p.file_name().unwrap_or_default().display()
        ),
        "replace" => Ok(Some(p)),
        "keep_both" => Ok(Some(free_name(&p))),
        _ => Ok(None),
    }
}

fn free_name(p: &Path) -> PathBuf {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| p.with_file_name(format!("{stem} {n}{ext}")))
        .find(|c| !exists(c))
        .expect("a free name")
}

/// Save uploaded bytes (base64) as `path`; folders above it are made.
pub fn upload(cwd: &Path, path: &str, data: &str, on_conflict: &str) -> Result<Uploaded> {
    let root = root_of(cwd)?;
    let p = resolve(&root, path)?;
    changeable(&root, &p)?;
    if data.len() > MAX_UPLOAD / 3 * 4 + 4 {
        bail!("too large to upload ({} MB at most)", MAX_UPLOAD >> 20);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .context("the upload is damaged")?;
    let Some(p) = place(p, on_conflict)? else {
        return Ok(Uploaded {
            path: None,
            conflict: true,
        });
    };
    write_file(&p, &bytes)?;
    Ok(Uploaded {
        path: Some(p.display().to_string()),
        conflict: false,
    })
}

/// Copy files and folders from elsewhere on this Mac into `dir` (dropped
/// from Finder). Only the Mac's own window calls this, never the phone.
pub fn import(
    cwd: &Path,
    dir: &str,
    sources: &[String],
    on_conflict: &str,
) -> Result<Vec<Uploaded>> {
    let root = root_of(cwd)?;
    let into = if dir.trim().is_empty() {
        root.clone()
    } else {
        resolve(&root, dir)?
    };
    changeable(&root, &into)?;
    let mut done = Vec::new();
    for source in sources {
        let src = PathBuf::from(source);
        let Some(name) = src.file_name() else {
            continue;
        };
        let real = src
            .canonicalize()
            .with_context(|| format!("{source} isn't there"))?;
        if into.starts_with(&real) {
            bail!("a folder can't be copied into itself");
        }
        let Some(dst) = place(into.join(name), on_conflict)? else {
            done.push(Uploaded {
                path: None,
                conflict: true,
            });
            continue;
        };
        forget_status();
        copy_all(&real, &dst)?;
        done.push(Uploaded {
            path: Some(dst.display().to_string()),
            conflict: false,
        });
    }
    Ok(done)
}

/// Copy a file, or a folder with what's in it (links inside are skipped).
fn copy_all(src: &Path, dst: &Path) -> Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for item in fs::read_dir(src)?.flatten() {
            if item.file_type().is_ok_and(|t| t.is_symlink()) {
                continue;
            }
            copy_all(&item.path(), &dst.join(item.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst).with_context(|| format!("can't copy {}", src.display()))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub path: String,
    pub display: String,
    /// Contents search: the line (from 1), the line's text around the match,
    /// and where the match is in it. Positions count UTF-16 units, as the
    /// editor and JavaScript strings do.
    pub line: Option<usize>,
    pub text: Option<String>,
    pub start: usize,
    pub len: usize,
    /// The match's column in the line (from 0).
    pub column: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Files with a match.
    pub files: usize,
    /// Stopped early: too many results, or it took too long.
    pub truncated: bool,
}

/// Search the session folder for files whose path matches `query`, or with
/// `contents`, for lines that do. `case`: match case; `regex`: the query is
/// a regular expression. Files git ignores, binary files and very large ones
/// are skipped.
pub fn search(cwd: &Path, query: &str, contents: bool, case: bool, regex: bool) -> Result<Found> {
    let root = root_of(cwd)?;
    let walk = ignore::WalkBuilder::new(&root)
        .hidden(false)
        .filter_entry(|e| !HIDDEN.contains(&e.file_name().to_string_lossy().as_ref()))
        .sort_by_file_name(|a, b| a.cmp(b))
        .build();
    let files = walk
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| {
            let rel = display(&root, e.path());
            (e.into_path(), rel)
        });
    search_files(files, query, contents, case, regex)
}

/// [`search`] over only `files` (path, and its name as shown): the files a
/// session touched. Files that are gone, binary or very large are skipped.
pub fn search_in(
    files: Vec<(PathBuf, String)>,
    query: &str,
    contents: bool,
    case: bool,
    regex: bool,
) -> Result<Found> {
    search_files(
        files.into_iter().filter(|(p, _)| p.is_file()),
        query,
        contents,
        case,
        regex,
    )
}

fn search_files(
    files: impl Iterator<Item = (PathBuf, String)>,
    query: &str,
    contents: bool,
    case: bool,
    regex: bool,
) -> Result<Found> {
    let mut found = Found {
        hits: Vec::new(),
        files: 0,
        truncated: false,
    };
    if query.trim().is_empty() {
        return Ok(found);
    }
    let pattern = if regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case)
        .size_limit(1 << 22)
        .build()
        .map_err(|e| anyhow::anyhow!("not a valid pattern: {e}"))?;
    // File names: every word of the query, in any order (unless a pattern).
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| if case { w.into() } else { w.to_lowercase() })
        .collect();
    let names_match = |rel: &str| {
        if regex {
            return re.is_match(rel);
        }
        let rel = if case {
            rel.to_string()
        } else {
            rel.to_lowercase()
        };
        words.iter().all(|w| rel.contains(w.as_str()))
    };

    let deadline = Instant::now() + SEARCH_TIME;
    let mut names: Vec<(usize, Hit)> = Vec::new();
    for (path, rel) in files {
        if Instant::now() > deadline {
            found.truncated = true;
            break;
        }
        let path = path.as_path();
        if !contents {
            if names_match(&rel) {
                // Matches in the file name first, then shorter paths.
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let rank = usize::from(!names_match(&name)) * 10_000 + rel.len();
                names.push((rank, hit(path, rel, None, None, 0, 0, 0)));
            }
            continue;
        }
        if fs::metadata(path).map_or(true, |m| m.len() > MAX_SEARCH_FILE) {
            continue;
        }
        let Ok(bytes) = fs::read(path) else { continue };
        if bytes.iter().take(8192).any(|b| *b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let before = found.hits.len();
        'lines: for (n, line) in text.lines().enumerate() {
            for m in re.find_iter(line) {
                if m.as_str().is_empty() {
                    continue;
                }
                if found.hits.len() - before >= MAX_MATCHES_PER_FILE {
                    break 'lines;
                }
                // The preview starts a little before the match, on a character boundary.
                let chars = line[..m.start()].chars().count();
                let from = line
                    .char_indices()
                    .nth(chars.saturating_sub(PREVIEW / 3))
                    .map_or(0, |(i, _)| i);
                let end = line[m.end()..]
                    .char_indices()
                    .nth(PREVIEW)
                    .map_or(line.len(), |(i, _)| m.end() + i);
                let utf16 = |s: &str| s.encode_utf16().count();
                found.hits.push(hit(
                    path,
                    rel.clone(),
                    Some(n + 1),
                    Some(line[from..end].to_string()),
                    utf16(&line[from..m.start()]),
                    utf16(m.as_str()),
                    utf16(&line[..m.start()]),
                ));
            }
        }
        if found.hits.len() > before {
            found.files += 1;
        }
        if found.hits.len() >= MAX_MATCHES {
            found.truncated = true;
            break;
        }
    }
    if !contents {
        names.sort_by_key(|(rank, _)| *rank);
        found.truncated |= names.len() > MAX_NAME_HITS;
        found.hits = names
            .into_iter()
            .take(MAX_NAME_HITS)
            .map(|(_, h)| h)
            .collect();
        found.files = found.hits.len();
    }
    Ok(found)
}

fn hit(
    path: &Path,
    display: String,
    line: Option<usize>,
    text: Option<String>,
    start: usize,
    len: usize,
    column: usize,
) -> Hit {
    Hit {
        path: path.display().to_string(),
        display,
        line,
        text,
        start,
        len,
        column,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::write(
            root.join("src/main.rs"),
            "fn main() {\n    println!(\"Hello\");\n}\n",
        )
        .unwrap();
        fs::write(root.join("src/deep/notes.md"), "hello again\n").unwrap();
        fs::write(root.join("README.md"), "# App\n").unwrap();
        (dir, root)
    }

    fn s(p: &Path) -> String {
        p.display().to_string()
    }

    #[test]
    fn nothing_outside_the_folder_is_reachable() {
        let (_d, root) = folder();
        let elsewhere = tempfile::tempdir().unwrap();
        let secret = elsewhere.path().join("secret.txt");
        fs::write(&secret, "no").unwrap();
        // .. and absolute paths
        assert!(resolve(&root, "../x").is_err());
        assert!(resolve(&root, &s(&secret)).is_err());
        assert!(resolve(&root, "src/../../x").is_err());
        assert!(list(&root, &s(elsewhere.path())).is_err());
        // a link out, and a dangling link (writing through it would create its target)
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(elsewhere.path(), root.join("out")).unwrap();
            assert!(save(&root, "out/secret.txt", "x", None, true).is_err());
            assert!(list(&root, "out").is_err());
            std::os::unix::fs::symlink(elsewhere.path().join("new.txt"), root.join("dangling"))
                .unwrap();
            assert!(save(&root, "dangling", "x", None, true).is_err());
            assert!(!elsewhere.path().join("new.txt").exists());
            // Deleting a link deletes the link, not what it points to.
            delete(&root, &["out".into()], true).unwrap();
            assert!(secret.exists() && !root.join("out").exists());
        }
        assert!(delete(&root, &[s(&root)], true).is_err());
        assert!(rename(&root, "README.md", "../README.md").is_err());
        assert!(upload(&root, "../up.txt", "eA==", "ask").is_err());
        // .git is never listed, read or changed
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/config"), "[remote]").unwrap();
        assert!(list(&root, ".git").is_err());
        assert!(save(&root, ".git/config", "x", None, true).is_err());
        assert!(create(&root, ".git/hooks/pre-commit", false).is_err());
        assert!(
            list(&root, "")
                .unwrap()
                .entries
                .iter()
                .all(|e| e.name != ".git")
        );
    }

    #[test]
    fn lists_folders_first_in_natural_order() {
        let (_d, root) = folder();
        for n in ["file10.txt", "file2.txt", "B.txt"] {
            fs::write(root.join(n), "").unwrap();
        }
        let l = list(&root, "").unwrap();
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            ["src", "B.txt", "file2.txt", "file10.txt", "README.md"]
        );
        assert_eq!(l.display, ".");
        let sub = list(&root, "src").unwrap();
        assert_eq!(sub.display, "src");
        assert!(sub.entries[0].dir && sub.entries[0].name == "deep");
    }

    #[test]
    fn saving_notices_changes_made_meanwhile() {
        let (_d, root) = folder();
        let main = s(&root.join("src/main.rs"));
        let v1 = version_of(Path::new(&main)).unwrap();
        let r = save(&root, &main, "fn main() {}\n", Some(&v1), false).unwrap();
        assert!(r.saved);
        let v2 = r.version.unwrap();
        // Claude changes it meanwhile: the old version no longer saves.
        fs::write(&main, "fn main() { claude(); }\n").unwrap();
        let r = save(&root, &main, "mine\n", Some(&v2), false).unwrap();
        assert_eq!((r.saved, r.conflict), (false, Some("changed")));
        assert_eq!(
            fs::read_to_string(&main).unwrap(),
            "fn main() { claude(); }\n"
        );
        // ...unless the person says so.
        assert!(save(&root, &main, "mine\n", Some(&v2), true).unwrap().saved);
        // The same text written again is no change.
        let v3 = version_of(Path::new(&main)).unwrap();
        fs::write(&main, "mine\n").unwrap();
        assert!(
            save(&root, &main, "mine 2\n", Some(&v3), false)
                .unwrap()
                .saved
        );
        // Deleted meanwhile, or a new file whose name is taken.
        let v4 = version_of(Path::new(&main)).unwrap();
        fs::remove_file(&main).unwrap();
        assert_eq!(
            save(&root, &main, "x", Some(&v4), false).unwrap().conflict,
            Some("deleted")
        );
        assert_eq!(
            save(&root, "README.md", "x", None, false).unwrap().conflict,
            Some("exists")
        );
        assert!(
            save(&root, "new/dir/file.txt", "x", None, false)
                .unwrap()
                .saved
        );
        assert_eq!(
            fs::read_to_string(root.join("new/dir/file.txt")).unwrap(),
            "x"
        );
    }

    #[cfg(unix)]
    #[test]
    fn saving_keeps_permissions_line_endings_and_links() {
        use std::os::unix::fs::PermissionsExt;
        let (_d, root) = folder();
        let script = root.join("run.sh");
        fs::write(&script, "echo hi\r\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        save(&root, &s(&script), "echo bye\r\n", None, true).unwrap();
        assert_eq!(
            fs::metadata(&script).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read(&script).unwrap(), b"echo bye\r\n");
        // Through a link inside the folder: the file it points to changes.
        std::os::unix::fs::symlink(root.join("README.md"), root.join("readme-link")).unwrap();
        save(&root, "readme-link", "# Linked\n", None, true).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("README.md")).unwrap(),
            "# Linked\n"
        );
        assert!(root.join("readme-link").is_symlink());
        // No temporary files left behind.
        assert!(
            fs::read_dir(&root)
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_only_files_and_hard_links_stay_as_they_are() {
        use std::os::unix::fs::PermissionsExt;
        let (_d, root) = folder();
        let locked = root.join("locked.txt");
        fs::write(&locked, "keep").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(save(&root, "locked.txt", "changed", None, true).is_err());
        assert_eq!(fs::read_to_string(&locked).unwrap(), "keep");
        // Two names for one file: renaming one onto the other is refused, not a silent no-op.
        fs::hard_link(root.join("README.md"), root.join("other.md")).unwrap();
        assert!(rename(&root, "README.md", "other.md").is_err());
    }

    #[test]
    fn create_rename_and_delete() {
        let (_d, root) = folder();
        let made = create(&root, "src/new/mod.rs", false).unwrap();
        assert!(Path::new(&made).is_file());
        assert!(create(&root, "src/new/mod.rs", false).is_err());
        create(&root, "assets", true).unwrap();
        assert!(root.join("assets").is_dir());

        assert!(
            rename(&root, "README.md", "src/main.rs").is_err(),
            "never replaces"
        );
        assert!(
            rename(&root, "src", "src/deep/src").is_err(),
            "not into itself"
        );
        let to = rename(&root, "README.md", "docs/README.md").unwrap();
        assert!(Path::new(&to).is_file() && !root.join("README.md").exists());
        // A change of case only.
        rename(&root, "docs/README.md", "docs/readme.md").unwrap();
        assert!(
            fs::read_dir(root.join("docs"))
                .unwrap()
                .flatten()
                .any(|e| e.file_name() == "readme.md")
        );

        delete(
            &root,
            &["src/deep".into(), "assets".into(), "missing.txt".into()],
            true,
        )
        .unwrap();
        assert!(!root.join("src/deep").exists() && !root.join("assets").exists());
        // A folder and something in it, together.
        delete(&root, &["src/new/mod.rs".into(), "src/new".into()], true).unwrap();
        assert!(!root.join("src/new").exists());
    }

    #[test]
    fn uploads_ask_replace_or_keep_both() {
        let (_d, root) = folder();
        let hi = base64::engine::general_purpose::STANDARD.encode("hi");
        let up = upload(&root, "up/a.txt", &hi, "ask").unwrap();
        assert_eq!(fs::read_to_string(up.path.unwrap()).unwrap(), "hi");
        let again = upload(
            &root,
            "up/a.txt",
            &base64::engine::general_purpose::STANDARD.encode("new"),
            "ask",
        )
        .unwrap();
        assert!(again.conflict && again.path.is_none());
        assert_eq!(fs::read_to_string(root.join("up/a.txt")).unwrap(), "hi");
        let both = upload(&root, "up/a.txt", &hi, "keep_both")
            .unwrap()
            .path
            .unwrap();
        assert!(Path::new(&both).ends_with("up/a 2.txt"), "{both}");
        upload(
            &root,
            "up/a.txt",
            &base64::engine::general_purpose::STANDARD.encode("new"),
            "replace",
        )
        .unwrap();
        assert_eq!(fs::read_to_string(root.join("up/a.txt")).unwrap(), "new");
        assert!(upload(&root, "up/b.txt", "not base64!", "ask").is_err());
        assert!(
            upload(&root, "src", &hi, "replace").is_err(),
            "a folder isn't replaced"
        );
    }

    #[test]
    fn imports_files_and_folders_from_elsewhere() {
        let (_d, root) = folder();
        let other = tempfile::tempdir().unwrap();
        fs::create_dir_all(other.path().join("pics/sub")).unwrap();
        fs::write(other.path().join("pics/sub/a.png"), [0u8, 1, 2]).unwrap();
        fs::write(other.path().join("one.txt"), "1").unwrap();
        let sources = [
            s(&other.path().join("pics")),
            s(&other.path().join("one.txt")),
        ];
        let done = import(&root, "src", &sources, "ask").unwrap();
        assert!(done.iter().all(|u| u.path.is_some()));
        assert_eq!(
            fs::read(root.join("src/pics/sub/a.png")).unwrap(),
            [0, 1, 2]
        );
        assert!(import(&root, "src", &sources[1..], "ask").unwrap()[0].conflict);
        assert!(import(&root, "src", &[s(&root.join("src"))], "keep_both").is_err());
    }

    #[test]
    fn searches_names_and_contents() {
        let (_d, root) = folder();
        let names = search(&root, "md", false, false, false).unwrap();
        let shown: Vec<_> = names.hits.iter().map(|h| h.display.as_str()).collect();
        assert_eq!(shown, ["README.md", "src/deep/notes.md"]);
        let words = search(&root, "deep notes", false, false, false).unwrap();
        assert_eq!(words.hits.len(), 1);

        let found = search(&root, "hello", true, false, false).unwrap();
        assert_eq!(found.files, 2);
        let h = &found.hits[0];
        assert_eq!(
            (h.display.as_str(), h.line, h.column, h.len),
            ("src/deep/notes.md", Some(1), 0, 5)
        );
        let h = &found.hits[1];
        assert_eq!((h.line, h.column), (Some(2), 14));
        assert_eq!(
            &h.text.as_deref().unwrap()[h.start..h.start + h.len],
            "Hello"
        );
        assert_eq!(
            search(&root, "hello", true, true, false).unwrap().files,
            1,
            "match case"
        );
        assert_eq!(
            search(&root, r"print\w+!", true, false, true)
                .unwrap()
                .hits
                .len(),
            1
        );
        assert!(search(&root, "(", true, false, true).is_err());
        // Positions are UTF-16 units, as the editor counts them: 13 characters, the emoji two units.
        fs::write(root.join("emoji.txt"), "let s = \"😀\"; foo\n").unwrap();
        let h = search(&root, "foo", true, false, false)
            .unwrap()
            .hits
            .remove(0);
        assert_eq!((h.column, h.start, h.len), (14, 14, 3));
    }

    #[test]
    fn git_state_of_a_folders_entries() {
        let Some(git) = files::git_bin() else {
            return; // no developer tools on this Mac
        };
        let (_d, root) = folder();
        let run = |args: &[&str]| {
            assert!(
                std::process::Command::new(git)
                    .arg("-C")
                    .arg(&root)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "T"]);
        fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "first"]);
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::write(root.join("target/debug/app"), "").unwrap();
        fs::write(root.join("run.log"), "").unwrap();
        fs::write(root.join("src/deep/notes.md"), "changed\n").unwrap();
        fs::write(root.join("new.txt"), "").unwrap();

        let l = list(&root, "").unwrap();
        let e = |n: &str| l.entries.iter().find(|e| e.name == n).unwrap().clone();
        assert!(e("target").ignored && e("run.log").ignored);
        assert_eq!(e("new.txt").git.as_deref(), Some("??"));
        assert!(e("src").changed && !e("README.md").changed && e("README.md").git.is_none());
        let inside = list(&root, "target/debug").unwrap();
        assert!(
            inside.entries[0].ignored,
            "everything in an ignored folder is"
        );
        // Search skips what git ignores.
        assert!(
            search(&root, "app", false, false, false)
                .unwrap()
                .hits
                .iter()
                .all(|h| !h.display.starts_with("target"))
        );
    }
}
