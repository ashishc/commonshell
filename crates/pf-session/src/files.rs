//! The files a session touched: what Claude read, edited or wrote (from the
//! tool calls in its chat log), with each file's git state, and a view of one
//! file: its content (text, Markdown or an image) and, when git has changes
//! for it, the diff (uncommitted, or committed during the session).
//!
//! Only files the session touched can be viewed, so a phone asking through
//! the session API can't read anything else on the Mac.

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
const MAX_TEXT: usize = 512 * 1024;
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
    /// Written whole (created, or replaced).
    pub written: bool,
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
}

#[derive(Debug, Clone, Serialize)]
pub struct Diff {
    /// `uncommitted` (working tree against HEAD, or a new file) or
    /// `committed` (commits made since the session started).
    pub source: String,
    /// Unified diff; commits are separated by `commit <hash> <subject>` lines.
    pub text: String,
    pub truncated: bool,
}

/// What each tool call did to a file.
fn file_of(name: &str, input: &serde_json::Value) -> Option<(String, &'static str)> {
    let path = |key: &str| input[key].as_str().map(str::to_string);
    match name {
        "Read" => Some((path("file_path")?, "read")),
        "Edit" | "MultiEdit" => Some((path("file_path")?, "edited")),
        "Write" => Some((path("file_path")?, "written")),
        "NotebookEdit" => Some((path("notebook_path")?, "edited")),
        _ => None,
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn display(path: &Path, cwd: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(cwd)
        && !rel.as_os_str().is_empty()
    {
        return rel.display().to_string();
    }
    match home().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rel) => format!("~/{}", rel.display()),
        None => path.display().to_string(),
    }
}

/// The files `log` touched, most recently touched first, without git state.
pub fn touched_in(log: &[ChatItem], cwd: &Path) -> Vec<TouchedFile> {
    let mut order: Vec<String> = Vec::new();
    let mut files: HashMap<String, TouchedFile> = HashMap::new();
    for item in log {
        let ChatItem::ToolUse { name, input, .. } = item else {
            continue;
        };
        let Some((raw, action)) = file_of(name, input) else {
            continue;
        };
        let path = if Path::new(&raw).is_absolute() {
            PathBuf::from(&raw)
        } else {
            cwd.join(&raw)
        };
        let key = path.display().to_string();
        let f = files.entry(key.clone()).or_insert_with(|| TouchedFile {
            path: key.clone(),
            display: display(&path, cwd),
            read: false,
            edited: false,
            written: false,
            exists: false,
            git: None,
        });
        match action {
            "read" => f.read = true,
            "edited" => f.edited = true,
            _ => f.written = true,
        }
        order.retain(|k| *k != key);
        order.push(key);
    }
    order
        .into_iter()
        .rev()
        .filter_map(|k| files.remove(&k))
        .map(|mut f| {
            f.exists = Path::new(&f.path).exists();
            f
        })
        .collect()
}

/// The files `log` touched, with their git state.
pub fn touched(log: &[ChatItem], cwd: &Path) -> Vec<TouchedFile> {
    let mut files = touched_in(log, cwd);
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
                files[i].git = status.get(&rel).cloned();
            }
        }
    }
    files
}

/// The repository a path is in: the nearest folder above it with `.git`.
fn repo_of(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .skip(1)
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

fn rel_in(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()
        .map(|r| r.display().to_string())
}

/// `git`, if usable without prompting: on a Mac without the developer
/// tools, /usr/bin/git only offers to install them.
fn git_bin() -> Option<&'static Path> {
    static GIT: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIT.get_or_init(|| {
        let found = std::env::split_paths(crate::spawn::login_path())
            .map(|d| d.join("git"))
            .find(|p| p.is_file())?;
        if found == Path::new("/usr/bin/git") {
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
fn git(root: &Path, args: &[&str], ok_codes: &[i32]) -> Option<Vec<u8>> {
    let mut child = Command::new(git_bin()?)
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

fn diff_of(file: &TouchedFile, session_id: &str) -> Option<Diff> {
    let path = Path::new(&file.path);
    let root = repo_of(path)?;
    let rel = rel_in(&root, path)?;
    let make = |source: &str, bytes: Vec<u8>| {
        let (text, truncated) = cut(String::from_utf8_lossy(&bytes).into_owned(), MAX_DIFF);
        (!text.trim().is_empty()).then(|| Diff {
            source: source.into(),
            text,
            truncated,
        })
    };
    if file.git.as_deref() == Some("??") {
        let out = git(
            &root,
            &["diff", "--no-index", "--no-color", "--", "/dev/null", &rel],
            &[1],
        )?;
        return make("uncommitted", out);
    }
    if file.git.is_some()
        && let Some(diff) = git(&root, &["diff", "--no-color", "HEAD", "--", &rel], &[])
            .and_then(|o| make("uncommitted", o))
    {
        return Some(diff);
    }
    let since = format!("--since=@{}", session_start(session_id)?);
    let out = git(
        &root,
        &[
            "log",
            &since,
            "-p",
            "--no-color",
            "--format=commit %h %s",
            "--",
            &rel,
        ],
        &[],
    )?;
    make("committed", out)
}

/// A view of one file the session touched; anything else is refused.
pub fn view(log: &[ChatItem], cwd: &Path, session_id: &str, path: &str) -> Result<FileView> {
    let files = touched(log, cwd);
    let Some(file) = files.into_iter().find(|f| f.path == path) else {
        bail!("{path} isn't a file this session touched");
    };
    let p = Path::new(&file.path);
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    Ok(FileView {
        content: content_of(p, &ext),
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

    fn tool(name: &str, input: serde_json::Value) -> ChatItem {
        ChatItem::ToolUse {
            id: "t".into(),
            name: name.into(),
            input,
        }
    }

    #[test]
    fn lists_touched_files_newest_first_with_what_was_done() {
        let cwd = Path::new("/work/app");
        let log = vec![
            tool("Read", json!({"file_path": "/work/app/src/a.rs"})),
            tool("Bash", json!({"command": "ls"})),
            tool("Edit", json!({"file_path": "/work/app/src/b.rs"})),
            tool("Write", json!({"file_path": "notes.md"})),
            tool("Edit", json!({"file_path": "/work/app/src/a.rs"})),
        ];
        let files = touched_in(&log, cwd);
        let names: Vec<_> = files.iter().map(|f| f.display.as_str()).collect();
        assert_eq!(names, ["src/a.rs", "notes.md", "src/b.rs"]);
        assert!(files[0].read && files[0].edited && !files[0].written);
        assert!(files[1].written && files[1].path == "/work/app/notes.md");
    }

    #[test]
    fn views_only_touched_files_and_shows_git_changes() {
        if git_bin().is_none() {
            return; // no developer tools on this Mac
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let run = |args: &[&str]| {
            assert!(
                Command::new(git_bin().unwrap())
                    .arg("-C")
                    .arg(&root)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "T"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        run(&["add", "a.txt"]);
        run(&["commit", "-qm", "first"]);
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        std::fs::write(root.join("new.md"), "# Hi\n").unwrap();
        std::fs::write(root.join("secret.txt"), "no\n").unwrap();

        let a = root.join("a.txt").display().to_string();
        let new = root.join("new.md").display().to_string();
        let log = vec![
            tool("Edit", json!({"file_path": a})),
            tool("Write", json!({"file_path": new})),
        ];
        let files = touched(&log, &root);
        assert_eq!(files[0].git.as_deref(), Some("??"));
        assert_eq!(files[1].git.as_deref(), Some(" M"));

        let v = view(&log, &root, "no-session", &a).unwrap();
        let diff = v.diff.unwrap();
        assert_eq!(diff.source, "uncommitted");
        assert!(diff.text.contains("-one") && diff.text.contains("+two"));
        assert!(matches!(v.content, Content::Text { ref text, .. } if text == "two\n"));

        let v = view(&log, &root, "no-session", &new).unwrap();
        assert!(matches!(v.content, Content::Markdown { .. }));
        assert!(v.diff.unwrap().text.contains("+# Hi"));

        let secret = root.join("secret.txt").display().to_string();
        assert!(view(&log, &root, "no-session", &secret).is_err());
    }

    /// A real session's files: `PF_SESSION=<id> PF_CWD=<dir> cargo test -p
    /// pf-session files::tests::print -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_a_sessions_files() {
        let id = std::env::var("PF_SESSION").unwrap();
        let cwd = PathBuf::from(std::env::var("PF_CWD").unwrap());
        let log = crate::chat::load_history(&id);
        let files = touched(&log, &cwd);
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
