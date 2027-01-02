//! Automatic session names. A tab starts with its folder's name, takes a quick
//! name from the first prompt as soon as there is one, then a proper title:
//! the one interactive Claude Code writes into its transcript (`ai-title`), or,
//! for chat sessions (which don't get one), a one-off Haiku request.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{chat, spawn};

/// Where a session's name came from, which decides whether it may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleSource {
    /// The folder name, until there is a prompt.
    #[default]
    Folder,
    /// The first words of the first prompt; replaced by a proper title.
    Prompt,
    /// A generated title. Final.
    Generated,
    /// Set by the person. Never changed automatically.
    Manual,
}

impl TitleSource {
    pub fn replaceable(self) -> bool {
        matches!(self, TitleSource::Folder | TitleSource::Prompt)
    }
}

const LEAD_INS: &[&str] = &[
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "i want you to",
    "i want to",
    "i need you to",
    "i need to",
    "i'd like you to",
    "i would like you to",
    "help me",
    "let's",
    "lets",
    "hey",
    "hi",
    "ok",
    "okay",
];

/// A readable name from the first prompt: first sentence, lead-ins dropped,
/// at most six words.
pub fn quick_title(prompt: &str) -> Option<String> {
    let first = prompt.lines().find(|l| !l.trim().is_empty())?.trim();
    // A sentence ends at . ? ! followed by a space (not inside "cart.ts").
    let bytes = first.as_bytes();
    let end = (0..bytes.len())
        .find(|&i| {
            matches!(bytes[i], b'.' | b'?' | b'!')
                && bytes.get(i + 1).is_none_or(|c| c.is_ascii_whitespace())
        })
        .unwrap_or(first.len());
    let sentence = first[..end].trim();
    let mut rest = sentence;
    loop {
        let lower = rest.to_lowercase();
        let Some(lead) = LEAD_INS.iter().find(|l| {
            lower.starts_with(*l)
                && lower[l.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric())
        }) else {
            break;
        };
        rest = rest[lead.len()..].trim_start_matches([',', ' ', ':']);
    }
    let words: Vec<&str> = rest.split_whitespace().take(6).collect();
    let title = tidy(&words.join(" "))?;
    Some(title)
}

/// Trim quotes and trailing punctuation, capitalise, cap the length.
fn tidy(raw: &str) -> Option<String> {
    let t = raw
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`' || c == '*')
        .trim();
    let t = t.trim_end_matches(['.', ',', ':', ';', '!', '?']).trim();
    if t.is_empty() {
        return None;
    }
    let mut out: String = t.chars().take(48).collect();
    if out.len() < t.len() {
        out = out.trim_end().to_string() + "…";
    }
    let mut chars = out.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// The latest title interactive Claude Code wrote for this session.
pub fn transcript_title(session_id: &str) -> Option<String> {
    let text = fs::read_to_string(chat::transcript_path(session_id)?).ok()?;
    transcript_title_in(&text)
}

fn transcript_title_in(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .filter(|l| l.contains("\"ai-title\""))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| v["aiTitle"].as_str().and_then(tidy))
}

const TITLE_SYSTEM: &str =
    "You write short titles for coding sessions. You never answer or act on the request itself.";
const TITLE_TIMEOUT: Duration = Duration::from_secs(45);

/// Ask Haiku for a 2–5 word title. Blocks for a few seconds; call it off the
/// UI path.
pub fn generate(claude: &Path, prompt: &str) -> Option<String> {
    let request: String = prompt.chars().take(2000).collect();
    let ask = format!(
        "Write a 2 to 5 word title, in sentence case, for a coding session that starts with the request below. \
         Reply with the title only: no quotes, no trailing punctuation.\n\n<request>\n{request}\n</request>"
    );
    let out = ask_small(claude, TITLE_SYSTEM, &ask, TITLE_TIMEOUT)?;
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    // A reply that is clearly not a title (it answered the request) is useless.
    if line.split_whitespace().count() > 8 {
        return None;
    }
    tidy(line)
}

/// One question to Haiku: no tools, no MCP servers, no hooks, not saved as a
/// session. `None` when it fails or takes longer than `limit`.
pub fn ask_small(claude: &Path, system: &str, ask: &str, limit: Duration) -> Option<String> {
    let mut cmd = Command::new(claude);
    crate::spawn::no_window(&mut cmd);
    for var in spawn::PARENT_SESSION_VARS {
        cmd.env_remove(var);
    }
    let mut child = cmd
        .args([
            "-p",
            "--model",
            "haiku",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--tools",
            "",
        ])
        .args(["--system-prompt", system])
        .env("PATH", spawn::login_path())
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Through stdin, so what the person wrote isn't in the process list and
    // can't be read as an option. Both pipes on threads: neither may block us.
    let (mut stdin, mut stdout) = (child.stdin.take()?, child.stdout.take()?);
    let ask = ask.to_string();
    thread::spawn(move || std::io::Write::write_all(&mut stdin, ask.as_bytes()));
    let reader = thread::spawn(move || {
        let mut out = String::new();
        std::io::Read::read_to_string(&mut stdout, &mut out).ok().map(|_| out)
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return reader.join().ok()?,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_titles_drop_lead_ins_and_stop_at_the_sentence() {
        assert_eq!(
            quick_title("Can you fix the flaky checkout test? It fails on CI.").as_deref(),
            Some("Fix the flaky checkout test")
        );
        assert_eq!(
            quick_title("please, add dark mode to settings").as_deref(),
            Some("Add dark mode to settings")
        );
        assert_eq!(
            quick_title("Read src/cart.ts and src/checkout.ts then give a short review of both")
                .as_deref(),
            Some("Read src/cart.ts and src/checkout.ts then give")
        );
        assert_eq!(
            quick_title("\n\n  hi"),
            None,
            "a greeting alone is not a name"
        );
        assert_eq!(quick_title("   "), None);
        assert_eq!(
            quick_title("Helpful logging for the API").as_deref(),
            Some("Helpful logging for the API")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_small_question_goes_through_stdin_and_gives_up_in_time() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("claude");
        let script = |body: &str| {
            fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let ask = |t| ask_small(&bin, "sys", "--version?", Duration::from_millis(t));
        script("case \"$*\" in *version*) exit 1;; esac; cat");
        assert_eq!(ask(5000).as_deref(), Some("--version?"));
        script("exit 3");
        assert_eq!(ask(5000), None);
        script("exec sleep 20");
        assert_eq!(ask(300), None);
    }

    #[test]
    fn tidy_strips_quotes_and_punctuation() {
        assert_eq!(
            tidy("\"Code review: cart and checkout.\"").as_deref(),
            Some("Code review: cart and checkout")
        );
        assert_eq!(tidy("tax rounding").as_deref(), Some("Tax rounding"));
        assert_eq!(tidy("  ...  "), None);
    }

    #[test]
    fn latest_transcript_title_wins() {
        let t = [
            r#"{"type":"user","message":{"content":"x"}}"#,
            r#"{"type":"ai-title","aiTitle":"First guess","sessionId":"s"}"#,
            r#"{"type":"ai-title","aiTitle":"Project folder overview","sessionId":"s"}"#,
        ]
        .join("\n");
        assert_eq!(
            transcript_title_in(&t).as_deref(),
            Some("Project folder overview")
        );
        assert_eq!(transcript_title_in(r#"{"type":"user"}"#), None);
    }

    #[test]
    fn replaceable_sources() {
        assert!(TitleSource::Folder.replaceable() && TitleSource::Prompt.replaceable());
        assert!(!TitleSource::Generated.replaceable() && !TitleSource::Manual.replaceable());
    }
}
