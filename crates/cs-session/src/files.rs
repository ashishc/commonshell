//! The files a session touched: what Claude read, edited or wrote (from the
//! tool calls in its chat log), files in the session folder named in the
//! person's prompts or the agent's tool calls, and files the person made or
//! uploaded in the Files panel, with each file's git state, and a view of one
//! file: its content (text, Markdown or an image) and, when git has changes
//! for it, the diff (uncommitted, or committed during the session).
//!
//! Files in the session folder can be viewed (and edited, see
//! [`crate::workspace`]); elsewhere, only files the session touched, so a
//! phone asking through the session API can't read anything else on the Mac.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Result, bail};
use base64::Engine;
use serde::Serialize;

use crate::chat::ChatItem;

/// Text shown in full up to this size; larger files are cut.
pub(crate) const MAX_TEXT: usize = 512 * 1024;
/// Images up to this size are sent (as base64).
const MAX_IMAGE: u64 = 4 * 1024 * 1024;
/// A diff is cut after this much.
const MAX_DIFF: usize = 512 * 1024;
/// One git command may take this long.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TouchedFile {
    /// Absolute path.
    pub path: String,
    /// Relative to the session folder when inside it, else with `~`.
    pub display: String,
    pub read: bool,
    pub edited: bool,
    /// Written whole (created, or replaced), by the agent or by the person
    /// in the Files panel (new file, upload).
    pub written: bool,
    /// Named in a prompt or a tool call (a path in a shell command, a
    /// search), and a file in the session folder.
    pub referred: bool,
    pub exists: bool,
    /// Git's two-letter status (`" M"`, `"A "`, `"??"`, ...) when the file is
    /// in a repository and has changes; `None` when clean or not in git.
    pub git: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
        truncated: bool,
    },
    Markdown {
        text: String,
        truncated: bool,
    },
    /// Base64 with its media type.
    Image {
        mime: String,
        data: String,
    },
    Binary {
        size: u64,
    },
    TooLarge {
        size: u64,
    },
    Missing,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileView {
    pub path: String,
    pub display: String,
    /// The extension, for code highlighting.
    pub language: Option<String>,
    pub content: Content,
    pub diff: Option<Diff>,
    /// What the file is now ([`crate::workspace::version_of`]): a save
    /// from this view is refused if it changed meanwhile.
    pub version: Option<String>,
    /// Why the text can't be edited here; `None` when it can.
    pub readonly: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diff {
    /// `uncommitted` (working tree against HEAD, or a new file), `committed`
    /// (commits this person made since the session started), or `both`
    /// (commits, then a `Uncommitted changes` line and the rest).
    pub source: String,
    /// Unified diff; commits are separated by `commit <hash> <subject>` lines.
    pub text: String,
    pub truncated: bool,
}

/// What each tool call did to files (shell commands can touch several).
fn files_of(name: &str, input: &serde_json::Value, shell: &Path) -> Vec<(PathBuf, &'static str)> {
    let path = |key: &str| input[key].as_str().map(PathBuf::from);
    let one = |file: Option<PathBuf>, action| file.map(|f| vec![(f, action)]).unwrap_or_default();
    match name {
        "Read" => one(path("file_path"), "read"),
        "Edit" | "MultiEdit" => one(path("file_path"), "edited"),
        "Write" => one(path("file_path"), "written"),
        "NotebookEdit" => one(path("notebook_path"), "edited"),
        // Files read or changed with shell commands (`cat`, `sed -i`, `>`, ...).
        "Bash" => input["command"]
            .as_str()
            .map(|c| crate::shell_paths::files_of(c, shell))
            .unwrap_or_default(),
        // Other agents over ACP: named by title, with the tool's kind alongside.
        _ => {
            let file = path("path")
                .or_else(|| path("file_path"))
                .or_else(|| input["_locations"][0]["path"].as_str().map(PathBuf::from));
            match input["_kind"].as_str() {
                Some("read") => one(file, "read"),
                Some("edit" | "delete" | "move") => one(file, "edited"),
                Some("execute") => {
                    let dir = input["cwd"].as_str().map(PathBuf::from);
                    let dir = dir.as_deref().filter(|d| d.is_absolute()).unwrap_or(shell);
                    input["command"]
                        .as_str()
                        .map(|c| crate::shell_paths::files_of(c, dir))
                        .unwrap_or_default()
                }
                _ => Vec::new(),
            }
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// A relative path as the UI and the phone show it: `/` between folders on
/// every system (the Files tree splits on it).
pub(crate) fn slashed(rel: &Path) -> String {
    let s = rel.display().to_string();
    if cfg!(windows) { s.replace('\\', "/") } else { s }
}

fn display(path: &Path, cwd: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(cwd)
        && !rel.as_os_str().is_empty()
    {
        return slashed(rel);
    }
    match home().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rel) => format!("~/{}", slashed(&rel)),
        None => path.display().to_string(),
    }
}

/// `path` with `.` and `..` resolved and symlinks followed where it exists,
/// so the same file always has the same key and matches git's paths.
fn normalize(path: &Path) -> PathBuf {
    if let Ok(p) = path.canonicalize() {
        return p;
    }
    let mut clean = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::ParentDir => {
                clean.pop();
            }
            std::path::Component::CurDir => {}
            other => clean.push(other),
        }
    }
    // A deleted file: its folder may still exist.
    match (
        clean.parent().and_then(|d| d.canonicalize().ok()),
        clean.file_name(),
    ) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => clean,
    }
}

/// Mentions are looked up on disk at most this many times per listing.
const MAX_MENTIONS: usize = 4000;
/// Tool-call fields that hold file contents, not paths: never scanned.
const CONTENT_KEYS: [&str; 6] = [
    "content",
    "new_string",
    "old_string",
    "edits",
    "text",
    "new_source",
];

/// Words in `text` that look like paths: `src/main.rs`, `./notes.md`,
/// `@README.md`, `~/x/y.txt`, `lib.rs:12`. Most aren't files; the caller
/// checks.
fn path_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '`'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | ','
                    | ';'
                    | '|'
                    | '&'
                    | '='
                    | ':'
                    | '*'
                    | '?'
                    | '$'
            )
    })
    .map(|w| w.trim_start_matches('@').trim_end_matches(['.', '!']))
    .filter(|w| {
        w.len() >= 2
            && w.len() <= 400
            && !w.starts_with('-')
            && (w.contains('/') || w.contains('.'))
            && w.chars().any(char::is_alphanumeric)
    })
}

/// Every string in a tool call's input, except file contents.
fn strings_in<'a>(v: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    match v {
        serde_json::Value::String(s) => out.push(s),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings_in(x, out)),
        serde_json::Value::Object(o) => {
            for (k, x) in o {
                if !CONTENT_KEYS.contains(&k.as_str()) {
                    strings_in(x, out);
                }
            }
        }
        _ => {}
    }
}

/// The list being built: each file once, in the order first seen.
struct Collect {
    cwd: PathBuf,
    home: Option<PathBuf>,
    order: Vec<String>,
    files: HashMap<String, TouchedFile>,
    looked: std::collections::HashSet<String>,
}

impl Collect {
    fn resolve(&self, raw: &str) -> PathBuf {
        let raw = match (raw.strip_prefix("~/"), &self.home) {
            (Some(rest), Some(h)) => h.join(rest),
            _ => PathBuf::from(raw),
        };
        normalize(&if raw.is_absolute() {
            raw
        } else {
            self.cwd.join(raw)
        })
    }

    fn mark(&mut self, path: &Path, action: &str) {
        let key = path.display().to_string();
        let f = self.files.entry(key.clone()).or_insert_with(|| {
            self.order.push(key.clone());
            TouchedFile {
                path: key.clone(),
                display: display(path, &self.cwd),
                read: false,
                edited: false,
                written: false,
                referred: false,
                exists: path.exists(),
                git: None,
            }
        });
        match action {
            "read" => f.read = true,
            "edited" => f.edited = true,
            "referred" => f.referred = true,
            _ => f.written = true,
        }
    }

    /// A word that may name a file: counted once it is a file in the
    /// session folder (not in git's own folder).
    fn mention(&mut self, word: &str) {
        if self.looked.len() >= MAX_MENTIONS || !self.looked.insert(word.to_string()) {
            return;
        }
        let p = self.resolve(word);
        if p.starts_with(&self.cwd)
            && p != self.cwd
            && !crate::workspace::in_git_dir(&self.cwd, &p)
            && p.is_file()
        {
            self.mark(&p, "referred");
        }
    }
}

/// The files `log` touched, most recently touched first, without git state.
/// Only tool calls that succeeded count as reads and writes: a read the
/// person refused (or that failed) gives no access to the file. Files named
/// in a prompt or a tool call count as referred to, if they are files in the
/// session folder (which can be viewed anyway).
pub fn touched_in(log: &[ChatItem], cwd: &Path) -> Vec<TouchedFile> {
    touched_with(log, cwd, &[])
}

/// [`touched_in`], plus `made`: files the person made or uploaded in the
/// Files panel (absolute paths, newest first), listed first.
pub fn touched_with(log: &[ChatItem], cwd: &Path, made: &[String]) -> Vec<TouchedFile> {
    let succeeded: std::collections::HashSet<&str> = log
        .iter()
        .filter_map(|item| match item {
            ChatItem::ToolResult {
                tool_use_id,
                is_error: false,
                ..
            } => Some(tool_use_id.as_str()),
            _ => None,
        })
        .collect();
    let mut c = Collect {
        cwd: normalize(cwd),
        home: home(),
        order: Vec::new(),
        files: HashMap::new(),
        looked: Default::default(),
    };
    for p in made {
        c.mark(&normalize(Path::new(p)), "written");
    }
    // Where each shell command started: Claude's shell keeps the folder a
    // `cd` left it in.
    let mut shell_dirs: HashMap<&str, PathBuf> = HashMap::new();
    let mut shell = c.cwd.clone();
    for item in log {
        if let ChatItem::ToolUse { id, name, input } = item
            && name == "Bash"
            && let Some(command) = input["command"].as_str()
        {
            shell_dirs.insert(id.as_str(), shell.clone());
            let after = crate::shell_paths::dir_after(command, &shell);
            if after != shell && after.is_dir() {
                shell = after;
            }
        }
    }
    // Newest first: walk the log backwards and keep the first sighting's place.
    for item in log.iter().rev() {
        match item {
            ChatItem::User { text } => {
                for w in path_words(text) {
                    c.mention(w);
                }
            }
            ChatItem::ToolUse { id, name, input } => {
                if succeeded.contains(id.as_str()) {
                    // A call's files last first: newest first, like the log.
                    let shell = shell_dirs.get(id.as_str()).unwrap_or(&c.cwd).clone();
                    for (raw, action) in files_of(name, input, &shell).into_iter().rev() {
                        let p = c.resolve(&raw.to_string_lossy());
                        c.mark(&p, action);
                    }
                }
                let mut strings = Vec::new();
                strings_in(input, &mut strings);
                for s in strings {
                    for w in path_words(s) {
                        c.mention(w);
                    }
                }
            }
            _ => {}
        }
    }
    let Collect {
        order, mut files, ..
    } = c;
    order.into_iter().filter_map(|k| files.remove(&k)).collect()
}

/// The files `log` touched and the person made (see [`touched_with`]),
/// with their git state.
pub fn touched(log: &[ChatItem], cwd: &Path, made: &[String]) -> Vec<TouchedFile> {
    let mut files = touched_with(log, cwd, made);
    add_git(&mut files);
    files
}

/// Fill in each file's git state: one `git status` per repository.
fn add_git(files: &mut [TouchedFile]) {
    let mut by_repo: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if let Some(root) = repo_of(Path::new(&f.path)) {
            by_repo.entry(root).or_default().push(i);
        }
    }
    for (root, idx) in by_repo {
        let rels: Vec<String> = idx
            .iter()
            .filter_map(|&i| rel_in(&root, Path::new(&files[i].path)))
            .collect();
        let status = git_status(&root, &rels);
        for &i in &idx {
            if let Some(rel) = rel_in(&root, Path::new(&files[i].path)) {
                // On a case-insensitive disk git may spell the path as in its index.
                files[i].git = status.get(&rel).cloned().or_else(|| {
                    status
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&rel))
                        .map(|(_, v)| v.clone())
                });
            }
        }
    }
}

/// The repository a path is in: the nearest folder above it with `.git`.
pub(crate) fn repo_of(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .skip(1)
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

pub(crate) fn rel_in(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root).ok().map(slashed)
}

/// `git`, if usable without prompting: on a Mac without the developer
/// tools, /usr/bin/git only offers to install them.
pub(crate) fn git_bin() -> Option<&'static Path> {
    static GIT: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIT.get_or_init(|| {
        let found = crate::engines::resolve("git", crate::spawn::login_path())?;
        if cfg!(target_os = "macos") && found == Path::new("/usr/bin/git") {
            let tools = Command::new("/usr/bin/xcode-select")
                .arg("-p")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !tools {
                return None;
            }
        }
        Some(found)
    })
    .as_deref()
}

/// Run git in `root`; its stdout, or `None` if it failed or took too long.
/// `ok_codes`: exit codes that still count as success (`diff --no-index`
/// exits 1 when files differ).
pub(crate) fn git(root: &Path, args: &[&str], ok_codes: &[i32]) -> Option<Vec<u8>> {
    let mut child = crate::spawn::no_window(&mut Command::new(git_bin()?))
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0") // never take the index lock from under the user
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?;
    let code = status.code().unwrap_or(-1);
    (code == 0 || ok_codes.contains(&code)).then_some(out)
}

/// `git status` for `rels` (relative to `root`): path → two-letter status.
fn git_status(root: &Path, rels: &[String]) -> HashMap<String, String> {
    let mut args = vec![
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--",
    ];
    args.extend(rels.iter().map(String::as_str));
    let Some(out) = git(root, &args, &[]) else {
        return HashMap::new();
    };
    let mut status = HashMap::new();
    let mut entries = out.split(|b| *b == 0).filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        let entry = String::from_utf8_lossy(entry);
        if entry.len() < 4 {
            continue;
        }
        let (code, path) = entry.split_at(3);
        let code = code[..2].to_string();
        // Renames and copies are followed by the old path.
        if code.starts_with('R') || code.starts_with('C') {
            entries.next();
        }
        status.insert(path.to_string(), code);
    }
    status
}

fn cut(text: String, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let end = (0..=max)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0);
    (text[..end].to_string(), true)
}

fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

fn content_of(path: &Path, ext: &str) -> Content {
    let Ok(meta) = std::fs::metadata(path) else {
        return Content::Missing;
    };
    if !meta.is_file() {
        return Content::Missing;
    }
    let size = meta.len();
    if let Some(mime) = image_mime(ext) {
        if size > MAX_IMAGE {
            return Content::TooLarge { size };
        }
        return match std::fs::read(path) {
            Ok(bytes) => Content::Image {
                mime: mime.into(),
                data: base64::engine::general_purpose::STANDARD.encode(bytes),
            },
            Err(_) => Content::Missing,
        };
    }
    let mut bytes = Vec::new();
    let read =
        std::fs::File::open(path).and_then(|f| f.take(MAX_TEXT as u64 + 4).read_to_end(&mut bytes));
    if read.is_err() {
        return Content::Missing;
    }
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return Content::Binary { size };
    }
    // A cut can split a character: drop the broken tail, not the file.
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) if size as usize > MAX_TEXT => {
            let valid = e.utf8_error().valid_up_to();
            String::from_utf8_lossy(&e.into_bytes()[..valid]).into_owned()
        }
        Err(_) => return Content::Binary { size },
    };
    let (text, cut_short) = cut(text, MAX_TEXT);
    let truncated = cut_short || size as usize > MAX_TEXT;
    if matches!(ext, "md" | "markdown" | "mdx") {
        Content::Markdown { text, truncated }
    } else {
        Content::Text { text, truncated }
    }
}

/// When the session started: its transcript's creation time.
fn session_start(session_id: &str) -> Option<u64> {
    let meta = std::fs::metadata(crate::chat::transcript_path(session_id)?).ok()?;
    let at = meta.created().or_else(|_| meta.modified()).ok()?;
    Some(at.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// git's empty tree: what a file is compared with before the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Starts the uncommitted part of a diff that also has commits.
const UNCOMMITTED_HEADER: &str = "Uncommitted changes";

/// The changes to `file`: commits this person made since the session
/// started, then uncommitted changes. Diffs are git's own unified format
/// (external diff tools and text conversions are turned off).
fn diff_of(file: &TouchedFile, session_id: &str) -> Option<Diff> {
    let path = Path::new(&file.path);
    let root = repo_of(path)?;
    let rel = rel_in(&root, path)?;
    let plain = ["--no-color", "--no-ext-diff", "--no-textconv"];
    let text = |bytes: Vec<u8>| {
        Some(String::from_utf8_lossy(&bytes).into_owned()).filter(|t| !t.trim().is_empty())
    };

    let committed = session_start(session_id).and_then(|start| {
        let since = format!("--since=@{start}");
        let me = git(&root, &["config", "user.email"], &[])
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())
            .filter(|e| !e.is_empty())
            .map(|e| format!("--author={e}"));
        let mut args = vec!["log", &since, "-p", "--format=commit %h %s"];
        args.extend(plain);
        if let Some(me) = &me {
            args.push(me);
        }
        args.extend(["--", &rel]);
        git(&root, &args, &[]).and_then(text)
    });

    let uncommitted = match file.git.as_deref() {
        None => None,
        Some("??") => {
            let mut args = vec!["diff", "--no-index"];
            args.extend(plain);
            args.extend(["--", "/dev/null", &rel]);
            git(&root, &args, &[1]).and_then(text)
        }
        Some(_) => {
            let has_head = git(&root, &["rev-parse", "--verify", "--quiet", "HEAD"], &[]).is_some();
            let mut args = vec!["diff"];
            args.extend(plain);
            args.extend([if has_head { "HEAD" } else { EMPTY_TREE }, "--", &rel]);
            git(&root, &args, &[]).and_then(text)
        }
    };

    let (source, text) = match (committed, uncommitted) {
        (Some(c), Some(u)) => ("both", format!("{c}\n{UNCOMMITTED_HEADER}\n{u}")),
        (Some(c), None) => ("committed", c),
        (None, Some(u)) => ("uncommitted", u),
        (None, None) => return None,
    };
    let (text, truncated) = cut(text, MAX_DIFF);
    Some(Diff {
        source: source.into(),
        text,
        truncated,
    })
}

/// A view of one file: in the session folder, or one the session touched
/// elsewhere (those are read only); anything else is refused.
pub fn view(log: &[ChatItem], cwd: &Path, session_id: &str, path: &str) -> Result<FileView> {
    let root = crate::workspace::root_of(cwd).ok();
    // Git's own folder only if the session itself read it (see `workspace::in_git_dir`).
    let inside = root.as_deref().and_then(|r| {
        crate::workspace::resolve(r, path)
            .ok()
            .filter(|p| !crate::workspace::in_git_dir(r, p))
    });
    let touched = touched_in(log, cwd).into_iter().find(|f| f.path == path);
    let file = match (touched, &inside) {
        (Some(f), _) => f,
        (None, Some(p)) if p.is_file() => TouchedFile {
            path: p.display().to_string(),
            display: display(p, root.as_deref().unwrap_or(cwd)),
            read: false,
            edited: false,
            written: false,
            referred: false,
            exists: true,
            git: None,
        },
        (None, Some(_)) => bail!("{path} isn't there"),
        (None, None) => bail!("{path} isn't in this session's folder or a file it touched"),
    };
    let mut one = [file];
    add_git(&mut one);
    let [file] = one;
    let p = Path::new(&file.path);
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let content = content_of(p, &ext);
    let readonly = match &content {
        _ if inside.is_none() => {
            Some("Outside this session's folder, so it can't be changed here.".into())
        }
        _ if p.components().any(|c| c.as_os_str() == ".git") => {
            Some("Files inside .git can't be changed here.".into())
        }
        Content::Text {
            truncated: true, ..
        }
        | Content::Markdown {
            truncated: true, ..
        } => Some("Too large to edit here.".into()),
        Content::Text { .. } | Content::Markdown { .. }
            if std::fs::metadata(p).is_ok_and(|m| m.permissions().readonly()) =>
        {
            Some("This file is read-only.".into())
        }
        _ => None,
    };
    Ok(FileView {
        version: crate::workspace::version_of(p),
        readonly,
        content,
        diff: diff_of(&file, session_id),
        language: (!ext.is_empty()).then(|| ext.clone()),
        path: file.path,
        display: file.display,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An absolute test path as this system writes it (`\\work\\app` on Windows).
    fn native(p: &str) -> String {
        Path::new(p).components().collect::<PathBuf>().display().to_string()
    }

    /// A tool call and its result (`ok`: whether it succeeded).
    fn call(n: usize, name: &str, input: serde_json::Value, ok: bool) -> [ChatItem; 2] {
        let id = format!("t{n}");
        [
            ChatItem::ToolUse {
                id: id.clone(),
                name: name.into(),
                input,
            },
            ChatItem::ToolResult {
                tool_use_id: id,
                content: String::new(),
                is_error: !ok,
            },
        ]
    }

    fn log(calls: Vec<(&str, serde_json::Value)>) -> Vec<ChatItem> {
        calls
            .into_iter()
            .enumerate()
            .flat_map(|(n, (name, input))| call(n, name, input, true))
            .collect()
    }

    #[test]
    fn lists_touched_files_newest_first_with_what_was_done() {
        let cwd = Path::new("/work/app");
        let log = log(vec![
            ("Read", json!({"file_path": "/work/app/src/a.rs"})),
            ("Bash", json!({"command": "ls"})),
            ("Edit", json!({"file_path": "/work/app/src/b.rs"})),
            ("Write", json!({"file_path": "notes.md"})),
            ("Edit", json!({"file_path": "/work/app/src/../src/a.rs"})),
        ]);
        let files = touched_in(&log, cwd);
        let names: Vec<_> = files.iter().map(|f| f.display.as_str()).collect();
        assert_eq!(names, ["src/a.rs", "notes.md", "src/b.rs"]);
        assert!(files[0].read && files[0].edited && !files[0].written);
        assert!(files[1].written && files[1].path == native("/work/app/notes.md"));
    }

    #[test]
    fn other_agents_calls_count_by_kind() {
        let cwd = Path::new("/work/app");
        let log = log(vec![
            ("Write File", json!({"_kind": "edit", "path": "/work/app/hello.txt", "text": "hi"})),
            ("Read a.rs", json!({"_kind": "read", "_locations": [{"path": "/work/app/a.rs"}]})),
            ("ls -la", json!({"_kind": "execute", "command": "ls -la", "cwd": "/work/app"})),
        ]);
        let files = touched_in(&log, cwd);
        let names: Vec<_> = files.iter().map(|f| (f.display.as_str(), f.read, f.edited)).collect();
        assert_eq!(names, [("a.rs", true, false), ("hello.txt", false, true)]);
    }

    #[test]
    fn files_named_in_prompts_and_tool_calls_count_when_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for f in ["src/a.rs", "notes.md", "docs/b.txt", "made.txt", "untouched.rs", ".git/config"] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
        }
        let outside = tempfile::tempdir().unwrap();
        let elsewhere = outside.path().canonicalize().unwrap().join("secret.txt");
        std::fs::write(&elsewhere, "x").unwrap();
        let mut log = vec![ChatItem::User {
            text: format!(
                "Look at @src/a.rs and notes.md. Not {} or .git/config, or gone.rs:3 (`src`).",
                elsewhere.display()
            ),
        }];
        log.extend(call(0, "Bash", json!({"command": "grep -n foo docs/b.txt | head", "description": "Search"}), true));
        // File contents are not paths, even if they look like them.
        log.extend(call(1, "Write", json!({"file_path": "out.md", "content": "see untouched.rs"}), true));
        let files = touched_with(&log, &root, &[root.join("made.txt").display().to_string()]);
        let got: Vec<_> = files.iter().map(|f| (f.display.as_str(), f.referred, f.written)).collect();
        assert_eq!(
            got,
            [
                ("made.txt", false, true),
                ("out.md", false, true),
                ("docs/b.txt", true, false),
                ("src/a.rs", true, false),
                ("notes.md", true, false),
            ]
        );
        // A shell tab (no conversation) has nothing.
        assert!(touched_in(&[], &root).is_empty());
    }

    #[test]
    fn refused_or_failed_calls_give_no_access() {
        let cwd = Path::new("/work/app");
        let mut log: Vec<ChatItem> = call(
            0,
            "Read",
            json!({"file_path": "/Users/me/.aws/credentials"}),
            false,
        )
        .into();
        // Asked, never answered.
        log.push(ChatItem::ToolUse { id: "t1".into(), name: "Read".into(), input: json!({"file_path": "/etc/hosts"}) });
        log.extend(call(2, "Read", json!({"file_path": "/work/app/ok.rs"}), true));
        let files = touched_in(&log, cwd);
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), [native("/work/app/ok.rs")]);
        assert!(view(&log, cwd, "s", "/Users/me/.aws/credentials").is_err());
    }


    #[test]
    fn views_only_touched_files_and_shows_git_changes() {
        if git_bin().is_none() {
            return; // no developer tools on this Mac
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let run = |args: &[&str]| {
            let out = Command::new(git_bin().unwrap())
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "T"]);
        // An external diff tool must not replace git's own diff.
        run(&["config", "diff.external", "false"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        run(&["add", "a.txt"]);
        run(&["commit", "-qm", "first"]);
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        std::fs::write(root.join("new.md"), "# Hi\n").unwrap();
        std::fs::write(root.join("secret.txt"), "no\n").unwrap();

        let a = root.join("a.txt").display().to_string();
        let new = root.join("new.md").display().to_string();
        let log = log(vec![
            ("Edit", json!({"file_path": a})),
            ("Write", json!({"file_path": new})),
        ]);
        let files = touched(&log, &root, &[]);
        assert_eq!(files[0].git.as_deref(), Some("??"));
        assert_eq!(files[1].git.as_deref(), Some(" M"));

        let v = view(&log, &root, "no-session", &a).unwrap();
        let diff = v.diff.unwrap();
        assert_eq!(diff.source, "uncommitted");
        assert!(
            diff.text.contains("-one") && diff.text.contains("+two"),
            "{}",
            diff.text
        );
        assert!(matches!(v.content, Content::Text { ref text, .. } if text == "two\n"));

        let v = view(&log, &root, "no-session", &new).unwrap();
        assert!(matches!(v.content, Content::Markdown { .. }));
        assert!(v.diff.unwrap().text.contains("+# Hi"));

        // Other files in the session folder can be viewed and edited too.
        let secret = root.join("secret.txt").display().to_string();
        let v = view(&log, &root, "no-session", &secret).unwrap();
        assert!(v.readonly.is_none() && v.version.is_some());
    }

    #[test]
    fn files_in_a_repository_without_commits_have_a_diff() {
        if git_bin().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let git_in = |args: &[&str]| {
            Command::new(git_bin().unwrap())
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
        };
        git_in(&["init", "-q"]);
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        git_in(&["add", "a.txt"]);
        let a = root.join("a.txt").display().to_string();
        let log = log(vec![("Write", json!({"file_path": a}))]);
        let diff = view(&log, &root, "no-session", &a).unwrap().diff.unwrap();
        assert!(diff.text.contains("+hello"), "{}", diff.text);
    }

    /// A real session's files: `CS_SESSION=<id> CS_CWD=<dir> cargo test -p
    /// cs-session files::tests::print -- --ignored --nocapture`.
    #[test]
    fn shell_commands_count_and_cd_carries_over() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("app/src")).unwrap();
        std::fs::write(root.join("app/src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("app/Cargo.toml"), "[package]\n").unwrap();
        let log = log(vec![
            ("Bash", json!({"command": "cd app && sed -n 1,20p src/main.rs"})),
            // The next command starts where the last `cd` left the shell.
            ("Bash", json!({"command": "sed -i '' 's/a/b/' Cargo.toml && echo hi > notes.txt"})),
            ("Bash", json!({"command": "cargo build 2>&1 | tail -3"})),
        ]);
        let files = touched_in(&log, &root);
        let names: Vec<_> = files
            .iter()
            .map(|f| (f.display.as_str(), f.read, f.edited, f.written))
            .collect();
        assert_eq!(
            names,
            [
                ("app/notes.txt", false, false, true),
                ("app/Cargo.toml", false, true, false),
                ("app/src/main.rs", true, false, false),
            ]
        );
    }

    #[test]
    #[ignore]
    fn print_a_sessions_files() {
        let id = std::env::var("CS_SESSION").unwrap();
        let cwd = PathBuf::from(std::env::var("CS_CWD").unwrap());
        let log = crate::chat::load_history(&id);
        let started = Instant::now();
        let listed = touched_in(&log, &cwd).len();
        println!("{} items, {listed} files listed in {:?}", log.len(), started.elapsed());
        let files = touched(&log, &cwd, &[]);
        for f in files.iter().take(15) {
            println!(
                "{:<4} r{} e{} w{} {}",
                f.git.as_deref().unwrap_or("-"),
                f.read as u8,
                f.edited as u8,
                f.written as u8,
                f.display
            );
        }
        println!("{} files", files.len());
        if let Some(f) = files.iter().find(|f| f.git.is_some()) {
            let v = view(&log, &cwd, &id, &f.path).unwrap();
            let diff = v
                .diff
                .map(|d| format!("{} diff, {} lines", d.source, d.text.lines().count()));
            println!(
                "view {}: {} / {:?}",
                f.display,
                serde_json::to_value(&v.content).unwrap()["kind"],
                diff
            );
        }
    }
}
