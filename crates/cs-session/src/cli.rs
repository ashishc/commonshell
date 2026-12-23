//! Coding agents the person starts by hand in a shell tab (`claude`,
//! `kiro-cli chat`, `agy`), and the conversations a phone reads as chat: Claude
//! Code's transcripts, and Kiro's and Antigravity's saved chats.
//!
//! A shell tab's foreground process is checked every couple of seconds (see
//! `Manager::spawn_terminal_watcher`). When it is one of these agents, the tab
//! gets a [`CliAgent`], and its conversation file is found: from the
//! command's own `--session-id`/`--resume`/`--resume-id`, or else the newest
//! one for that folder started since the command was.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use serde_json::{json, Value};

use crate::antigravity;
use crate::chat::{self, ChatItem};

/// Which agent runs in a shell tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    Claude,
    Kiro,
    Antigravity,
}

/// A coding agent running in a shell tab, shown on `SessionInfo`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CliAgent {
    pub engine: Engine,
    /// The agent's id for the conversation, once known (not sent to views).
    #[serde(skip)]
    pub session: Option<String>,
}

/// Where a tab's conversation is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Convo {
    /// `<claude config>/projects/<folder>/<id>.jsonl`.
    Claude(String),
    /// `~/.kiro/sessions/<folder hash>/<id>/messages.jsonl`.
    Kiro(String),
    /// `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`.
    Antigravity(String),
}

impl Convo {
    pub fn path(&self) -> Option<PathBuf> {
        match self {
            Convo::Claude(id) => chat::transcript_path(id),
            Convo::Kiro(id) => kiro_messages_path(&kiro_root()?, id),
            Convo::Antigravity(id) => antigravity::transcript_path(id),
        }
    }

    pub fn load(&self) -> Vec<ChatItem> {
        match self {
            Convo::Claude(id) => chat::load_history(id),
            Convo::Kiro(_) => self
                .path()
                .and_then(|p| fs::read_to_string(p).ok())
                .map(|t| parse_kiro(&t))
                .unwrap_or_default(),
            Convo::Antigravity(_) => self
                .path()
                .and_then(|p| fs::read_to_string(p).ok())
                .map(|t| antigravity::parse_transcript(&t))
                .unwrap_or_default(),
        }
    }

    /// The latest part, reading at most `max_bytes`; and whether earlier items were left out.
    pub fn load_tail(&self, max_bytes: u64) -> Option<(Vec<ChatItem>, bool)> {
        match self {
            Convo::Claude(id) => chat::load_history_tail(id, max_bytes),
            Convo::Kiro(_) => read_tail(&self.path()?, max_bytes, parse_kiro),
            Convo::Antigravity(_) => read_tail(&self.path()?, max_bytes, antigravity::parse_transcript),
        }
    }
}

fn read_tail(path: &Path, max_bytes: u64, parse: fn(&str) -> Vec<ChatItem>) -> Option<(Vec<ChatItem>, bool)> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let cut = len > max_bytes;
    if cut {
        file.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    }
    let mut raw = Vec::new();
    file.read_to_end(&mut raw).ok()?;
    // After a cut, begin at the first whole line.
    let start = if cut { raw.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1) } else { 0 };
    Some((parse(&String::from_utf8_lossy(&raw[start..])), cut))
}

/// Kiro keeps its chats here.
pub fn kiro_root() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".kiro/sessions"))
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && !id.contains('/') && !id.contains("..")
}

/// `<root>/<folder hash>/<id>/messages.jsonl`, whichever folder holds it.
pub fn kiro_messages_path(root: &Path, id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path().join(id).join("messages.jsonl"))
        .find(|p| p.is_file())
}

/// A Kiro `messages.jsonl` as chat items: what the person said, Kiro's
/// replies (not its reasoning), and its tool calls with their results.
pub fn parse_kiro(text: &str) -> Vec<ChatItem> {
    let mut items: Vec<ChatItem> = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let p = &v["payload"];
        match p["type"].as_str() {
            Some("user") => {
                let text = match &p["content"] {
                    Value::String(t) => t.clone(),
                    Value::Array(parts) => parts.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
                    _ => continue,
                };
                if !text.trim().is_empty() {
                    items.push(ChatItem::User { text });
                }
            }
            Some("assistant") if p["operationType"] == "Say" => {
                if let Some(t) = p["content"].as_str().filter(|t| !t.trim().is_empty()) {
                    items.push(ChatItem::Text { text: t.to_string() });
                }
            }
            Some("tool_call") => {
                let id = p["toolCallId"].as_str().unwrap_or_default().to_string();
                let tool = p["toolName"].as_str().unwrap_or("tool");
                let mut input = if p["args"].is_object() { p["args"].clone() } else { json!({}) };
                if let Some(kind) = kiro_kind(tool) {
                    input["_kind"] = json!(kind);
                }
                let name = p["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(tool).to_string();
                items.push(ChatItem::ToolUse { id, name, input });
            }
            Some("tool_result") => {
                let id = p["toolCallId"].as_str().unwrap_or_default().to_string();
                // The result says what kind of tool it was; the call may not have.
                if let Some(kind) = p["kind"].as_str().filter(|k| *k != "other") {
                    for it in items.iter_mut().rev() {
                        if let ChatItem::ToolUse { id: call, input, .. } = it
                            && *call == id
                        {
                            if input.get("_kind").is_none() {
                                input["_kind"] = json!(kind);
                            }
                            break;
                        }
                    }
                }
                let content = match &p["content"] {
                    Value::String(t) => t.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                let is_error = p["success"] == false || p["status"] == "failed";
                items.push(ChatItem::ToolResult { tool_use_id: id, content, is_error });
            }
            _ => {}
        }
    }
    items
}

/// Kiro's tool names as ACP tool kinds, so the Files tab sees the files it touched.
fn kiro_kind(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "fs_write" | "fs_append" | "write" | "str_replace" => "edit",
        "fs_read" | "read" | "read_file" => "read",
        "execute_bash" | "run_command" | "shell" => "execute",
        "grep_search" | "grep" | "glob" | "file_search" => "search",
        "fs_delete" | "delete" => "delete",
        _ => return None,
    })
}

/// What a command line runs: Claude Code's, Kiro's or Antigravity's chat, and the
/// conversation it names, if any. `args` as `ps` shows them.
pub fn classify(args: &[&str]) -> Option<(Engine, Option<String>)> {
    let base = |s: &str| {
        let name = s.rsplit(['/', '\\']).next().unwrap_or(s).trim_start_matches('-');
        // Windows: `C:\…\claude.exe`, `Claude.EXE`.
        match name.len().checked_sub(4).filter(|&i| cfg!(windows) && name[i..].eq_ignore_ascii_case(".exe")) {
            Some(i) => name[..i].to_lowercase(),
            None => name.to_string(),
        }
    };
    let (first, rest) = args.split_first()?;
    let mut name = base(first);
    let mut rest = rest;
    // `node …/claude`, `/bin/sh …/kiro-cli chat`: the script is the program.
    if ["node", "sh", "bash", "zsh", "python3", "python"].contains(&name.as_str())
        && let Some((script, after)) = rest.split_first()
        && script.contains('/')
    {
        name = base(script);
        if name == "cli.js" && script.contains("claude-code") {
            name = "claude".into();
        }
        rest = after;
    }
    let flag = |names: &[&str]| -> Option<String> {
        rest.iter().enumerate().find_map(|(i, a)| {
            names.iter().find_map(|n| {
                if a == n {
                    rest.get(i + 1).filter(|v| !v.starts_with('-')).map(|v| v.to_string())
                } else {
                    a.strip_prefix(&format!("{n}=")).map(str::to_string)
                }
            })
        })
    };
    match name.as_str() {
        "claude" => {
            // Claude Code's helpers (`claude mcp …`, `__otel-server`) aren't a chat.
            if rest.first().is_some_and(|a| !a.starts_with('-')) && !rest.is_empty() {
                let sub = rest[0];
                if sub.starts_with("__") || ["mcp", "config", "doctor", "update", "install", "setup-token", "migrate-installer"].contains(&sub) {
                    return None;
                }
            }
            if rest.iter().any(|a| *a == "-p" || *a == "--print") {
                return None;
            }
            Some((Engine::Claude, flag(&["--session-id", "--resume", "-r"])))
        }
        "kiro-cli" if rest.first() == Some(&"chat") || rest.is_empty() => {
            if rest.iter().any(|a| *a == "--list-sessions" || *a == "--no-interactive") {
                return None;
            }
            Some((Engine::Kiro, flag(&["--resume-id"])))
        }
        "kiro-cli-chat" => Some((Engine::Kiro, flag(&["--resume-id"]))),
        // Homebrew's `agy` runs a program called `antigravity`.
        "agy" | "antigravity" => {
            // `agy mcp …`, `agy acp` and one-shot prints aren't a chat.
            if rest.first().is_some_and(|a| !a.starts_with('-'))
                || rest.iter().any(|a| ["-p", "--print", "--prompt"].contains(a) || a.starts_with("--print=") || a.starts_with("--prompt="))
            {
                return None;
            }
            Some((Engine::Antigravity, flag(&["--conversation", "--resume", "-r"])))
        }
        _ => None,
    }
}

/// A process as `ps` shows it.
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub args: Vec<String>,
    /// When it started (from its elapsed time).
    pub started: SystemTime,
}

/// `ps` for these processes, in one call.
#[cfg(windows)]
pub fn ps(pids: &[i32]) -> HashMap<i32, ProcInfo> {
    pids.iter()
        .filter_map(|&pid| {
            let started = win::started(pid as u32)?;
            let args = win::command_line(pid as u32)?;
            Some((pid, ProcInfo { args, started }))
        })
        .collect()
}

/// `ps` for these processes, in one call.
#[cfg(not(windows))]
pub fn ps(pids: &[i32]) -> HashMap<i32, ProcInfo> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let list = pids.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
    let Ok(out) = std::process::Command::new("/bin/ps")
        .args(["-o", "pid=,etime=,args=", "-p", &list])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return HashMap::new();
    };
    parse_ps(&String::from_utf8_lossy(&out.stdout), SystemTime::now())
}

pub fn parse_ps(text: &str, now: SystemTime) -> HashMap<i32, ProcInfo> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid), Some(etime)) = (parts.next(), parts.next()) else { continue };
        let (Ok(pid), Some(elapsed)) = (pid.parse::<i32>(), parse_etime(etime)) else { continue };
        let args: Vec<String> = parts.map(str::to_string).collect();
        if args.is_empty() {
            continue;
        }
        out.insert(pid, ProcInfo { args, started: now.checked_sub(elapsed).unwrap_or(now) });
    }
    out
}

/// `ps` elapsed time: `[[dd-]hh:]mm:ss`.
fn parse_etime(s: &str) -> Option<Duration> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let nums = rest.split(':').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
    let secs = match nums.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    Some(Duration::from_secs(days * 86400 + secs))
}

/// A process's working folder (the person may have `cd`'d before starting the
/// agent). Windows doesn't say; the tab's folder stands in.
#[cfg(windows)]
pub fn proc_cwd(_pid: i32) -> Option<PathBuf> {
    None
}

/// A process's working folder (the person may have `cd`'d before starting the agent).
/// Linux has it in /proc (and no /usr/sbin/lsof).
#[cfg(target_os = "linux")]
pub fn proc_cwd(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// A process's working folder (the person may have `cd`'d before starting the agent).
#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn proc_cwd(pid: i32) -> Option<PathBuf> {
    // Linux says it in /proc (lsof is often not installed there, and not in /usr/sbin).
    if cfg!(target_os = "linux") {
        return fs::read_link(format!("/proc/{pid}/cwd")).ok();
    }
    let out = std::process::Command::new("/usr/sbin/lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix('n').map(PathBuf::from))
}

/// Windows has no foreground process group to read from a console, so a shell
/// tab's agent is found among its shell's child processes.
#[cfg(windows)]
pub mod win {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    /// Every running process: pid -> (parent pid, program file name).
    pub fn processes() -> HashMap<u32, (u32, String)> {
        let mut out = HashMap::new();
        // SAFETY: a snapshot handle we close, and an entry sized as the API asks.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        out
    }

    /// The agent the shell `shell` started (Claude Code, Kiro or Antigravity), if any.
    pub fn agent_child(procs: &HashMap<u32, (u32, String)>, shell: u32) -> Option<u32> {
        procs
            .iter()
            .filter(|(_, (parent, exe))| {
                *parent == shell
                    && ["claude.exe", "kiro-cli.exe", "kiro-cli-chat.exe", "agy.exe", "antigravity.exe"].iter().any(|n| exe.eq_ignore_ascii_case(n))
            })
            .map(|(pid, _)| *pid)
            .min()
    }

    /// When `pid` started.
    pub fn started(pid: u32) -> Option<SystemTime> {
        // SAFETY: a process handle we close; FILETIMEs the call fills in.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
            let ok = GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0;
            CloseHandle(h);
            if !ok {
                return None;
            }
            // 100 ns steps since 1601.
            let ticks = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
            Some(UNIX_EPOCH + Duration::from_micros(ticks.checked_sub(116_444_736_000_000_000)? / 10))
        }
    }

    /// `pid`'s command line split into words, asked once per process (it
    /// doesn't change) because it takes a PowerShell to read.
    pub fn command_line(pid: u32) -> Option<Vec<String>> {
        static SEEN: Mutex<Option<HashMap<(u32, SystemTime), Vec<String>>>> = Mutex::new(None);
        let key = (pid, started(pid)?);
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let seen = seen.get_or_insert_with(HashMap::new);
        if let Some(args) = seen.get(&key) {
            return Some(args.clone());
        }
        let out = crate::spawn::no_window(&mut std::process::Command::new("powershell"))
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!("(Get-CimInstance Win32_Process -Filter 'ProcessId={pid}').CommandLine"))
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let args = split_command_line(String::from_utf8_lossy(&out.stdout).trim());
        if args.is_empty() {
            return None;
        }
        seen.retain(|(p, _), _| started(*p).is_some());
        seen.insert(key, args.clone());
        Some(args)
    }

    /// Words of a Windows command line: spaces split them, except inside
    /// double quotes, which are dropped.
    pub fn split_command_line(line: &str) -> Vec<String> {
        let (mut words, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
        for c in line.chars() {
            match c {
                '"' => (quoted, any) = (!quoted, true),
                c if c.is_whitespace() && !quoted => {
                    if any || !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                    any = false;
                }
                c => word.push(c),
            }
        }
        if any || !word.is_empty() {
            words.push(word);
        }
        words
    }
}

/// Claude Code's folder name for a project: the path with every character
/// that isn't a letter or digit made `-`.
pub fn claude_slug(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Slack for clocks and `ps`'s whole seconds.
const SLACK: Duration = Duration::from_secs(3);

/// The Claude Code conversation a `claude` started at `since` in `cwd`
/// writes: the newest transcript there changed since then that no other tab has.
pub fn find_claude(projects: &Path, cwd: &Path, since: SystemTime, taken: &[String]) -> Option<String> {
    let since = since.checked_sub(SLACK).unwrap_or(since);
    fs::read_dir(projects.join(claude_slug(cwd)))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let id = p.file_name()?.to_str()?.strip_suffix(".jsonl")?.to_string();
            let modified = e.metadata().ok()?.modified().ok()?;
            (modified >= since && !taken.contains(&id)).then_some((modified, id))
        })
        .max()
        .map(|(_, id)| id)
}

/// The Kiro conversation a `kiro-cli chat` started at `since` in `cwd`
/// uses: the newest one for that folder changed since then that no other tab has.
pub fn find_kiro(root: &Path, cwd: &Path, since: SystemTime, taken: &[String]) -> Option<String> {
    let since = since.checked_sub(SLACK).unwrap_or(since);
    let since_utc: chrono::DateTime<chrono::Utc> = since.into();
    let cwd = cwd.to_string_lossy();
    let mut best: Option<(chrono::DateTime<chrono::Utc>, String)> = None;
    for folder in fs::read_dir(root).ok()?.flatten() {
        let Ok(convs) = fs::read_dir(folder.path()) else { continue };
        for conv in convs.flatten() {
            let meta = conv.path().join("session.json");
            // Skip old ones without reading them.
            let fresh = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t >= since);
            if !fresh(&meta) && !fresh(&conv.path().join("messages.jsonl")) {
                continue;
            }
            let Some(v) = fs::read_to_string(&meta).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
                continue;
            };
            let Some(id) = v["id"].as_str().filter(|id| safe_id(id) && !taken.iter().any(|t| t == id)) else {
                continue;
            };
            let here = v["workspacePaths"].as_array().into_iter().flatten().any(|p| p.as_str() == Some(&cwd));
            let updated = v["lastModifiedAt"].as_str().and_then(|t| t.parse::<chrono::DateTime<chrono::Utc>>().ok());
            if let (true, Some(updated)) = (here, updated)
                && updated >= since_utc
                && best.as_ref().is_none_or(|(b, _)| updated > *b)
            {
                best = Some((updated, id.to_string()));
            }
        }
    }
    best.map(|(_, id)| id)
}

/// The Antigravity conversation process `pid` has open: it holds
/// `presence/<id>.lock` for it, also when it continued an old one (`agy -c`).
#[cfg(not(windows))]
pub fn find_antigravity(pid: i32, _since: SystemTime, _taken: &[String]) -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/lsof")
        .args(["-a", "-p", &pid.to_string(), "-Fn"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    antigravity_lock(&String::from_utf8_lossy(&out.stdout))
}

/// Windows doesn't say which files a process has open: the newest
/// conversation changed since it started that no other tab has.
#[cfg(windows)]
pub fn find_antigravity(_pid: i32, since: SystemTime, taken: &[String]) -> Option<String> {
    let saved = antigravity::saved_sessions_in(&antigravity::cli_brain_dir()?);
    antigravity::new_session(&saved, since.checked_sub(SLACK).unwrap_or(since), taken)
}

/// The conversation id in `lsof -Fn` output with a presence lock in it.
#[cfg(any(not(windows), test))]
fn antigravity_lock(lsof: &str) -> Option<String> {
    lsof.lines().find_map(|l| {
        let (dir, file) = l.strip_prefix('n')?.rsplit_once('/')?;
        let id = file.strip_suffix(".lock").filter(|id| safe_id(id))?;
        dir.ends_with("/antigravity-cli/presence").then(|| id.to_string())
    })
}

#[cfg(test)]
#[path = "cli.test.rs"]
mod proc_cwd_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cs-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn notices_antigravity_started_by_hand() {
        let brew = "/opt/homebrew/Caskroom/antigravity-cli/1.5.16,52/antigravity";
        assert_eq!(classify(&[brew, "-c"]), Some((Engine::Antigravity, None)));
        assert_eq!(classify(&["agy"]), Some((Engine::Antigravity, None)));
        assert_eq!(
            classify(&["agy", "--agent", "commonshell", "--conversation", "c1"]),
            Some((Engine::Antigravity, Some("c1".into())))
        );
        assert_eq!(classify(&["agy", "-r", "c1"]), Some((Engine::Antigravity, Some("c1".into()))));
        assert_eq!(classify(&["agy", "--conversation=c1"]), Some((Engine::Antigravity, Some("c1".into()))));
        for not_chat in [&["agy", "acp"][..], &["agy", "mcp", "list"], &["agy", "-p", "hi"]] {
            assert_eq!(classify(not_chat), None, "{not_chat:?}");
        }
        let open = "p6188\nfcwd\nn/Users/me\nf42\nn/Users/me/.gemini/antigravity-cli/presence\nf99\nn/Users/me/.gemini/antigravity-cli/presence/5283-ab.lock\n";
        assert_eq!(antigravity_lock(open), Some("5283-ab".into()));
        assert_eq!(antigravity_lock("n/x/other/5283.lock\n"), None);
    }

    #[cfg(windows)]
    #[test]
    fn reads_windows_command_lines() {
        let words = win::split_command_line(r#""C:\Users\me\.local\bin\claude.exe" --resume "a b" -x"#);
        assert_eq!(words, [r"C:\Users\me\.local\bin\claude.exe", "--resume", "a b", "-x"]);
        let args: Vec<&str> = words.iter().map(String::as_str).collect();
        assert_eq!(classify(&args), Some((Engine::Claude, Some("a b".into()))));
        assert_eq!(classify(&["Claude.EXE", "-p", "hi"]), None);
        assert_eq!(classify(&["kiro-cli.exe", "chat"]), Some((Engine::Kiro, None)));
        assert_eq!(win::split_command_line(r#"a "" b"#), ["a", "", "b"]);
    }

    #[test]
    fn kiro_messages_become_chat_items() {
        let text = [
            r#"{"id":"1","payload":{"type":"agent_note","content":"internal"}}"#,
            r#"{"id":"2","payload":{"type":"user","content":"make hello.txt"}}"#,
            r#"{"id":"3","payload":{"type":"assistant","operationType":"Reasoning","content":"thinking"}}"#,
            r#"{"id":"4","payload":{"type":"assistant","operationType":"Say","content":"Writing it now."}}"#,
            r#"{"id":"5","payload":{"type":"tool_call","toolCallId":"t1","toolName":"fs_write","title":"","args":{"path":"/p/hello.txt","text":"hi"}}}"#,
            r#"{"id":"6","payload":{"type":"tool_result","toolCallId":"t1","kind":"edit","status":"completed","success":true,"content":"done"}}"#,
            r#"{"id":"7","payload":{"type":"tool_call","toolCallId":"t2","toolName":"mystery","title":"Look around","args":{"path":"/p"}}}"#,
            r#"{"id":"8","payload":{"type":"tool_result","toolCallId":"t2","kind":"read","status":"failed","success":false,"content":"nope"}}"#,
            r#"not json"#,
            r#"{"id":"9","payload":{"type":"turn_end","stopReason":"end_turn"}}"#,
        ]
        .join("\n");
        let items = parse_kiro(&text);
        assert_eq!(items.len(), 6, "{items:?}");
        assert!(matches!(&items[0], ChatItem::User { text } if text == "make hello.txt"));
        assert!(matches!(&items[1], ChatItem::Text { text } if text == "Writing it now."));
        match &items[2] {
            ChatItem::ToolUse { id, name, input } => {
                assert_eq!((id.as_str(), name.as_str()), ("t1", "fs_write"));
                assert_eq!(input["_kind"], "edit");
                assert_eq!(input["path"], "/p/hello.txt");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(&items[3], ChatItem::ToolResult { tool_use_id, is_error: false, .. } if tool_use_id == "t1"));
        // The kind comes from the result when the tool name says nothing.
        assert!(matches!(&items[4], ChatItem::ToolUse { name, input, .. } if name == "Look around" && input["_kind"] == "read"));
        assert!(matches!(&items[5], ChatItem::ToolResult { is_error: true, .. }));
    }

    #[test]
    fn kiro_chat_tail_starts_at_a_whole_line() {
        let dir = tmp("tail");
        let conv = dir.join("hash/sess_1");
        fs::create_dir_all(&conv).unwrap();
        let lines: Vec<String> = (0..50)
            .map(|i| format!(r#"{{"payload":{{"type":"user","content":"message number {i}"}}}}"#))
            .collect();
        fs::write(conv.join("messages.jsonl"), lines.join("\n")).unwrap();
        let path = kiro_messages_path(&dir, "sess_1").unwrap();
        let (all, cut) = read_tail(&path, 1 << 20, parse_kiro).unwrap();
        assert_eq!((all.len(), cut), (50, false));
        let (tail, cut) = read_tail(&path, 300, parse_kiro).unwrap();
        assert!(cut && !tail.is_empty() && tail.len() < 10);
        assert!(matches!(tail.last(), Some(ChatItem::User { text }) if text == "message number 49"));
        assert!(kiro_messages_path(&dir, "../x").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn command_lines_that_are_agents() {
        let c = |s: &str| classify(&s.split(' ').collect::<Vec<_>>());
        assert_eq!(c("claude"), Some((Engine::Claude, None)));
        assert_eq!(c("/Users/me/.local/bin/claude --resume abc"), Some((Engine::Claude, Some("abc".into()))));
        assert_eq!(c("claude --session-id=xyz"), Some((Engine::Claude, Some("xyz".into()))));
        assert_eq!(c("claude --continue"), Some((Engine::Claude, None)));
        assert_eq!(c("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"), Some((Engine::Claude, None)));
        assert_eq!(c("claude -p hello"), None);
        assert_eq!(c("claude mcp list"), None);
        assert_eq!(c("/x/claude __otel-server"), None);
        assert_eq!(c("kiro-cli chat"), Some((Engine::Kiro, None)));
        assert_eq!(c("kiro-cli chat --resume-id sess_9"), Some((Engine::Kiro, Some("sess_9".into()))));
        assert_eq!(c("kiro-cli"), Some((Engine::Kiro, None)));
        assert_eq!(c("kiro-cli-chat chat"), Some((Engine::Kiro, None)));
        assert_eq!(c("kiro-cli acp"), None);
        assert_eq!(c("kiro-cli chat --list-sessions -f json"), None);
        assert_eq!(c("/bin/sh /Users/me/bin/kiro-cli chat"), Some((Engine::Kiro, None)));
        assert_eq!(c("bash -c claude"), None);
        assert_eq!(c("/bin/zsh /Users/me/notes.sh"), None);
        assert_eq!(c("-zsh"), None);
        assert_eq!(c("vim notes.md"), None);
    }

    #[test]
    fn ps_output_and_elapsed_times() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let got = parse_ps("  101    01:05 claude --resume abc\n 202 1-02:03:04 -zsh\nbad line\n", now);
        assert_eq!(got[&101].args, ["claude", "--resume", "abc"]);
        assert_eq!(now.duration_since(got[&101].started).unwrap(), Duration::from_secs(65));
        assert_eq!(now.duration_since(got[&202].started).unwrap(), Duration::from_secs(86400 + 7384));
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn finds_the_new_claude_transcript_for_the_folder() {
        let projects = tmp("claude");
        let cwd = Path::new("/Users/me/code/my.app");
        assert_eq!(claude_slug(cwd), "-Users-me-code-my-app");
        let dir = projects.join(claude_slug(cwd));
        fs::create_dir_all(&dir).unwrap();
        let since = SystemTime::now();
        fs::write(dir.join("aaa.jsonl"), "{}").unwrap();
        fs::write(dir.join("bbb.jsonl"), "{}").unwrap();
        fs::write(dir.join("notes.txt"), "").unwrap();
        let found = find_claude(&projects, cwd, since, &["aaa".into()]);
        assert_eq!(found.as_deref(), Some("bbb"));
        // Started later than every file there: nothing yet.
        assert_eq!(find_claude(&projects, cwd, since + Duration::from_secs(60), &[]), None);
        assert_eq!(find_claude(&projects, Path::new("/elsewhere"), since, &[]), None);
        fs::remove_dir_all(&projects).unwrap();
    }

    #[test]
    fn finds_the_new_kiro_chat_for_the_folder() {
        let root = tmp("kiro");
        let since = SystemTime::now();
        let iso = |t: SystemTime| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339();
        let conv = |hash: &str, id: &str, cwd: &str, at: SystemTime| {
            let d = root.join(hash).join(id);
            fs::create_dir_all(&d).unwrap();
            let meta = json!({"id": id, "workspacePaths": [cwd], "lastModifiedAt": iso(at)});
            fs::write(d.join("session.json"), meta.to_string()).unwrap();
            fs::write(d.join("messages.jsonl"), "").unwrap();
        };
        conv("h1", "sess_old", "/Users/me/app", since - Duration::from_secs(3600));
        conv("h1", "sess_new", "/Users/me/app", since + Duration::from_secs(1));
        conv("h1", "sess_taken", "/Users/me/app", since + Duration::from_secs(2));
        conv("h2", "sess_other", "/Users/me/other", since + Duration::from_secs(3));
        let found = find_kiro(&root, Path::new("/Users/me/app"), since, &["sess_taken".into()]);
        assert_eq!(found.as_deref(), Some("sess_new"));
        assert_eq!(find_kiro(&root, Path::new("/Users/me/none"), since, &[]), None);
        fs::remove_dir_all(&root).unwrap();
    }
}
