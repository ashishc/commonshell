//! Chat items: the transport-neutral shape of a conversation, built from
//! `claude -p --output-format stream-json` lines (live) or from the session
//! transcript Claude Code keeps on disk (history after a mode switch).

use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatItem {
    User {
        text: String,
    },
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// End of a turn.
    Done {
        is_error: bool,
        result: Option<String>,
        /// Prompt tokens, including cached ones.
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        duration_ms: Option<u64>,
        /// Tools that were refused this turn.
        denied: Vec<String>,
    },
    /// Claude asks to use a tool that needs approval. Answered with
    /// [`crate::Manager::respond`]; `decision` is set once answered.
    Permission {
        request_id: String,
        tool_use_id: Option<String>,
        tool_name: String,
        /// Claude Code's one-line summary, e.g. the file name.
        description: Option<String>,
        input: Value,
        /// Rules Claude Code suggests for "allow for this session".
        suggestions: Vec<Value>,
        decision: Option<Decision>,
        /// Who answered, when not the person: a paired agent's name (its
        /// `answer_prompt`, see [`crate::Manager::respond_as_agent`]), so the
        /// Mac and phone cards say "Allowed by Muse".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answered_by: Option<String>,
    },
    /// Something the app says, not Claude (process exited, failed to start).
    Notice {
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and apply Claude Code's suggested rules for the rest of the session.
    AllowSession,
    Deny,
}

/// The control response for a permission request (stream-json control protocol).
pub fn permission_response(
    request_id: &str,
    decision: Decision,
    input: &Value,
    suggestions: &[Value],
) -> Value {
    let answer = match decision {
        Decision::Allow => serde_json::json!({"behavior": "allow", "updatedInput": input}),
        Decision::AllowSession => {
            serde_json::json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": suggestions})
        }
        Decision::Deny => {
            serde_json::json!({"behavior": "deny", "message": "The user declined this in Commonshell."})
        }
    };
    serde_json::json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": answer},
    })
}

/// What one stream-json line means for the session.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub items: Vec<ChatItem>,
    /// `system/init`: the process is up and reading input.
    pub ready: bool,
    /// `result`: the turn ended.
    pub turn_done: bool,
    /// A permission request: the turn waits for an answer.
    pub awaiting: bool,
    /// The turn ended because Claude's limit is used up: what Claude said.
    pub limit: Option<String>,
    /// When a used-up plan limit resets (Unix seconds); comes before `limit`.
    pub limit_resets_at: Option<i64>,
}

/// Claude's usage limit stopped a session's last turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// Claude's words, e.g. "You've hit your session limit · resets 3pm".
    pub message: String,
    /// Unix seconds, when Claude gave it.
    pub resets_at: Option<i64>,
}

/// Claude Code subscription quota snapshot parsed from `claude -p "/usage"`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeQuota {
    /// Percentage used of the rolling 5-hour session window (0..=100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_used_pct: Option<u8>,
    /// Human-readable reset string for the 5-hour window, e.g. "Dec 5 at 11:50am (America/Chicago)".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_resets: Option<String>,
    /// Percentage used of the rolling 7-day weekly window (0..=100), max across weekly lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_used_pct: Option<u8>,
    /// Human-readable reset string for the weekly window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_resets: Option<String>,
}

/// Parse the text output of `claude -p "/usage" --no-session-persistence --output-format text`.
///
/// Expected lines (Claude Code 2.1.x):
/// - `Current session: 100% used · resets Dec 5 at 11:50am (America/Chicago)`
/// - `Current week (all models): 70% used · resets Dec 7 at 10pm (America/Chicago)`
pub fn parse_claude_usage_output(text: &str) -> Option<ClaudeQuota> {
    let mut quota = ClaudeQuota::default();
    for raw in text.lines() {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        let is_session = lower.starts_with("current session");
        let is_week = lower.starts_with("current week");
        if !is_session && !is_week {
            continue;
        }
        let Some((_, rest)) = line.split_once(':') else { continue };
        let pct = parse_leading_pct(rest);
        let resets = extract_resets(rest);
        if is_session {
            if let Some(p) = pct {
                quota.session_used_pct = Some(p);
            }
            if resets.is_some() {
                quota.session_resets = resets;
            }
        } else if is_week {
            if let Some(p) = pct {
                if quota.weekly_used_pct.is_none_or(|cur| p >= cur) {
                    quota.weekly_used_pct = Some(p);
                    if resets.is_some() {
                        quota.weekly_resets = resets;
                    }
                }
            }
        }
    }
    if quota.session_used_pct.is_some() || quota.weekly_used_pct.is_some() {
        Some(quota)
    } else {
        None
    }
}

fn parse_leading_pct(s: &str) -> Option<u8> {
    let pct_pos = s.find('%')?;
    let num_part = s[..pct_pos].trim();
    let digits: String = num_part.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let rev: String = digits.chars().rev().collect();
    rev.parse::<u16>().ok().map(|v| v.min(100) as u8)
}

fn extract_resets(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    let idx = lower.find("resets ")?;
    let val = s[idx + "resets ".len()..].trim();
    (!val.is_empty()).then(|| val.to_string())
}

/// Probe Claude Code's subscription quota without consuming model tokens:
/// `claude -p "/usage" --no-session-persistence --output-format text`.
/// Returns `None` if the binary is unavailable, times out, or produces no usage lines.
pub fn probe_claude_usage(claude_bin: &Path, timeout: std::time::Duration) -> Option<ClaudeQuota> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(claude_bin)
        .args(["-p", "/usage", "--no-session-persistence", "--output-format", "text"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut buf = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut buf);
                }
                return parse_claude_usage_output(&buf);
            }
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Claude Code's message for a used-up plan limit ("You've hit your session /
/// 5-hour / weekly limit · resets …"). Only for text with no status beside
/// it: a transcript read back, or a Claude Code too old to send one.
pub fn is_limit_text(text: &str) -> bool {
    let t = text.trim();
    t.len() < 300 && t.starts_with("You've hit your ") && t.contains("limit")
}

/// Whether a `result` line says the turn ended on a limit: a plan's
/// (`usage_limit_reached`), or a 429 that Claude Code stopped retrying.
/// Overload, sign-in and other errors are not limits.
fn hit_limit(v: &Value) -> bool {
    v["is_error"] == true
        && (v["api_error"] == "usage_limit_reached"
            || v["api_error_status"] == 429
            || v["result"].as_str().is_some_and(is_limit_text))
}

/// Parse one stdout line. Non-JSON lines (login-shell noise) are ignored.
pub fn parse_stream_line(line: &str) -> Parsed {
    let mut out = Parsed::default();
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return out;
    };
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => out.ready = true,
        Some("assistant") => out.items = assistant_items(&v["message"]["content"]),
        // Our own messages are not echoed; only tool results arrive as `user`.
        Some("user") => out.items = tool_results(&v["message"]["content"]),
        Some("control_request") if v["request"]["subtype"] == "can_use_tool" => {
            let r = &v["request"];
            out.awaiting = true;
            out.items.push(ChatItem::Permission {
                request_id: v["request_id"].as_str().unwrap_or_default().to_string(),
                tool_use_id: r["tool_use_id"].as_str().map(String::from),
                tool_name: r["tool_name"].as_str().unwrap_or("a tool").to_string(),
                description: r["description"].as_str().map(String::from),
                input: r["input"].clone(),
                suggestions: r["permission_suggestions"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
                decision: None,
                answered_by: None,
            });
        }
        // Sent whenever the plan's limits are reported; only `rejected` is used up.
        Some("rate_limit_event") if v["rate_limit_info"]["status"] == "rejected" => {
            out.limit_resets_at = v["rate_limit_info"]["resetsAt"].as_i64();
        }
        Some("result") => {
            out.turn_done = true;
            if hit_limit(&v) {
                out.limit = Some(
                    v["result"]
                        .as_str()
                        .unwrap_or("Claude's usage limit is used up")
                        .to_string(),
                );
            }
            let denied = v["permission_denials"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|d| d["tool_name"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            out.items.push(ChatItem::Done {
                is_error: v["is_error"].as_bool().unwrap_or(false),
                result: v["result"].as_str().map(String::from),
                input_tokens: input_tokens(&v["usage"]),
                output_tokens: v["usage"]["output_tokens"].as_u64(),
                duration_ms: v["duration_ms"].as_u64(),
                denied,
            });
        }
        _ => {}
    }
    out
}

/// Everything the model read this turn: fresh, cache-written and cache-read.
fn input_tokens(usage: &Value) -> Option<u64> {
    let parts = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ]
    .map(|k| usage[k].as_u64());
    parts
        .iter()
        .any(Option::is_some)
        .then(|| parts.iter().flatten().sum())
}

fn assistant_items(content: &Value) -> Vec<ChatItem> {
    let Some(blocks) = content.as_array() else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter_map(|b| match b["type"].as_str()? {
            "text" => {
                let text = b["text"].as_str()?;
                (!text.trim().is_empty()).then(|| ChatItem::Text {
                    text: text.to_string(),
                })
            }
            "tool_use" => Some(ChatItem::ToolUse {
                id: b["id"].as_str()?.to_string(),
                name: b["name"].as_str()?.to_string(),
                input: b["input"].clone(),
            }),
            _ => None, // thinking, redacted blocks
        })
        .collect()
}

fn tool_results(content: &Value) -> Vec<ChatItem> {
    let Some(blocks) = content.as_array() else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|b| b["type"] == "tool_result")
        .map(|b| ChatItem::ToolResult {
            tool_use_id: b["tool_use_id"].as_str().unwrap_or_default().to_string(),
            content: result_text(&b["content"]),
            is_error: b["is_error"].as_bool().unwrap_or(false),
        })
        .collect()
}

/// Tool result content is a string or a list of blocks; keep the text parts.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().map(String::from),
                Some("image") => Some("[image]".to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Text the interactive CLI stores as a user turn but the person never typed:
/// slash-command wrappers, caveats, system reminders.
fn is_synthetic(text: &str) -> bool {
    let t = text.trim_start();
    t.is_empty() || t.starts_with('<') || t.starts_with("Caveat:")
}

/// Rebuild the visible conversation from a transcript file.
pub fn parse_transcript(text: &str) -> Vec<ChatItem> {
    let mut items = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["isSidechain"] == true || v["isMeta"] == true {
            continue;
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("user") => match content {
                Value::String(s) if !is_synthetic(s) => items.push(user_item(s)),
                Value::Array(blocks) => {
                    for b in blocks {
                        if b["type"] == "text"
                            && let Some(s) = b["text"].as_str()
                            && !is_synthetic(s)
                        {
                            items.push(user_item(s));
                        }
                    }
                    items.extend(tool_results(content));
                }
                _ => {}
            },
            Some("assistant") => items.extend(assistant_items(content)),
            _ => {}
        }
    }
    items
}

fn claude_config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude"))
}

/// Where Claude Code keeps its transcripts, one folder per project.
pub fn projects_dir() -> Option<PathBuf> {
    Some(claude_config_dir()?.join("projects"))
}

/// Find `<config>/projects/<cwd-slug>/<session>.jsonl`. The slug scheme is
/// Claude Code's business, so search every project folder for the file name.
pub fn transcript_path(session_id: &str) -> Option<PathBuf> {
    transcript_path_in(&claude_config_dir()?.join("projects"), session_id)
}

fn transcript_path_in(projects: &Path, session_id: &str) -> Option<PathBuf> {
    let name = format!("{session_id}.jsonl");
    fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|e| e.path().join(&name))
        .find(|p| p.is_file())
}

/// What the person sent, except Claude Code's note that they stopped a turn,
/// which reads better as a notice than as something they said.
fn user_item(text: &str) -> ChatItem {
    if text.starts_with("[Request interrupted by user") {
        ChatItem::Notice {
            text: "Stopped.".into(),
        }
    } else {
        ChatItem::User {
            text: text.to_string(),
        }
    }
}

/// The end of a conversation, reading at most `max_bytes` of the transcript
/// (a long session is megabytes; a phone shows only its latest part). Returns
/// the items and whether the start was cut off.
pub fn load_history_tail(session_id: &str, max_bytes: u64) -> Option<(Vec<ChatItem>, bool)> {
    read_tail(&transcript_path(session_id)?, max_bytes)
}

fn read_tail(path: &Path, max_bytes: u64) -> Option<(Vec<ChatItem>, bool)> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len <= max_bytes {
        let mut text = String::new();
        file.read_to_string(&mut text).ok()?;
        return Some((parse_transcript(&text), false));
    }
    file.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw).ok()?;
    // Begin at the first whole line: the cut may fall inside one.
    let start = raw.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
    let text = String::from_utf8_lossy(&raw[start..]);
    Some((parse_transcript(&text), true))
}

/// Conversation so far, or empty if the session has not been used yet.
pub fn load_history(session_id: &str) -> Vec<ChatItem> {
    transcript_path(session_id)
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|t| parse_transcript(&t))
        .unwrap_or_default()
}

/// The first thing the person asked, for session lists. Stops reading at it.
pub fn first_prompt(session_id: &str) -> Option<String> {
    let file = fs::File::open(transcript_path(session_id)?).ok()?;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains("\"user\"") {
            continue;
        }
        if let Some(ChatItem::User { text }) = parse_transcript(&line).into_iter().next() {
            let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut short: String = one_line.chars().take(160).collect();
            if short.len() < one_line.len() {
                short.push('…');
            }
            return Some(short);
        }
    }
    None
}

/// When the conversation last changed (Unix seconds).
pub fn last_active(session_id: &str) -> Option<u64> {
    let modified = fs::metadata(transcript_path(session_id)?)
        .ok()?
        .modified()
        .ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// Whether `--resume` will find a conversation (a file with no turns does not count).
pub fn has_conversation(session_id: &str) -> bool {
    let Some(text) = transcript_path(session_id).and_then(|p| fs::read_to_string(p).ok()) else {
        return false;
    };
    text.lines().any(|l| {
        serde_json::from_str::<Value>(l)
            .is_ok_and(|v| matches!(v["type"].as_str(), Some("user" | "assistant")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_used_up_limit_is_told_from_other_errors() {
        // As Claude Code 2.1.335+ sends them, trimmed.
        let event = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1796331677,"rateLimitType":"five_hour"}}"#;
        assert_eq!(parse_stream_line(event).limit_resets_at, Some(1796331677));
        let allowed = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1796331677}}"#;
        assert_eq!(parse_stream_line(allowed), Parsed::default());
        let limit = |line: &str| parse_stream_line(line).limit;
        let plan = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"api_error":"usage_limit_reached","result":"You've hit your limit · resets 3:01pm (America/Chicago)"}"#;
        assert_eq!(limit(plan).as_deref(), Some("You've hit your limit · resets 3:01pm (America/Chicago)"));
        let api_key = r#"{"type":"result","is_error":true,"api_error_status":429,"result":"API Error: Request rejected (429)"}"#;
        assert!(limit(api_key).is_some());
        let older = r#"{"type":"result","is_error":true,"result":"You've hit your weekly limit · resets Nov 18 at 3pm"}"#;
        assert!(limit(older).is_some());
        for other in [
            r#"{"type":"result","is_error":true,"api_error_status":529,"result":"API Error: Overloaded"}"#,
            r#"{"type":"result","is_error":true,"api_error_status":401,"result":"Login expired · Please run /login"}"#,
            r#"{"type":"result","is_error":false,"result":"You've hit your limit is what the page says"}"#,
        ] {
            assert_eq!(limit(other), None, "{other}");
        }
    }

    #[test]
    fn parses_claude_slash_usage_output() {
        let sample = "\
You are currently using your subscription to power your Claude Code usage

Current session: 100% used · resets Dec 5 at 11:50am (America/Chicago)
Current week (all models): 70% used · resets Dec 7 at 10pm (America/Chicago)

What's contributing to your usage?
";
        let q = parse_claude_usage_output(sample).expect("parsed quota");
        assert_eq!(q.session_used_pct, Some(100));
        assert_eq!(q.session_resets.as_deref(), Some("Dec 5 at 11:50am (America/Chicago)"));
        assert_eq!(q.weekly_used_pct, Some(70));
        assert_eq!(q.weekly_resets.as_deref(), Some("Dec 7 at 10pm (America/Chicago)"));

        // When both all-models and per-model weekly lines exist, takes the stricter (max) percentage.
        let multi = "\
Current session: 42% used · resets 3:00pm
Current week (all models): 55% used · resets Dec 8 at 1pm
Current week (Opus only): 88% used · resets Dec 8 at 1pm
";
        let q2 = parse_claude_usage_output(multi).expect("parsed multi");
        assert_eq!(q2.session_used_pct, Some(42));
        assert_eq!(q2.weekly_used_pct, Some(88));

        // Unrelated output returns None.
        assert_eq!(parse_claude_usage_output("hello world"), None);
    }

    #[test]
    fn init_marks_ready() {
        let p = parse_stream_line(r#"{"type":"system","subtype":"init","session_id":"x"}"#);
        assert!(p.ready && p.items.is_empty());
    }

    #[test]
    fn assistant_text_and_tool_use_skip_thinking() {
        let line = json!({"type":"assistant","message":{"content":[
            {"type":"thinking","thinking":"","signature":"s"},
            {"type":"text","text":"Running it"},
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"echo hi"}}
        ]}})
        .to_string();
        assert_eq!(
            parse_stream_line(&line).items,
            vec![
                ChatItem::Text {
                    text: "Running it".into()
                },
                ChatItem::ToolUse {
                    id: "t1".into(),
                    name: "Bash".into(),
                    input: json!({"command":"echo hi"})
                },
            ]
        );
    }

    #[test]
    fn tool_result_string_and_blocks() {
        let line = json!({"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"t1","content":"hi","is_error":false},
            {"type":"tool_result","tool_use_id":"t2","content":[{"type":"text","text":"a"},{"type":"image"}],"is_error":true}
        ]}})
        .to_string();
        assert_eq!(
            parse_stream_line(&line).items,
            vec![
                ChatItem::ToolResult {
                    tool_use_id: "t1".into(),
                    content: "hi".into(),
                    is_error: false
                },
                ChatItem::ToolResult {
                    tool_use_id: "t2".into(),
                    content: "a\n[image]".into(),
                    is_error: true
                },
            ]
        );
    }

    #[test]
    fn result_ends_turn_with_denials() {
        let line = json!({"type":"result","subtype":"success","is_error":false,"result":"TWO",
            "total_cost_usd":0.01,"duration_ms":900,"permission_denials":[{"tool_name":"Write"}],
            "usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":900,"output_tokens":5}})
        .to_string();
        let p = parse_stream_line(&line);
        assert!(p.turn_done);
        assert_eq!(
            p.items,
            vec![ChatItem::Done {
                is_error: false,
                result: Some("TWO".into()),
                input_tokens: Some(1002),
                output_tokens: Some(5),
                duration_ms: Some(900),
                denied: vec!["Write".into()],
            }]
        );
    }

    #[test]
    fn permission_requests_and_responses() {
        let line = json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool",
            "tool_name":"Write","input":{"file_path":"/a/b.txt","content":"x"},"description":"b.txt",
            "permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}],
            "tool_use_id":"t1"}})
        .to_string();
        let p = parse_stream_line(&line);
        assert!(p.awaiting);
        let ChatItem::Permission {
            request_id,
            tool_name,
            suggestions,
            decision,
            ..
        } = &p.items[0]
        else {
            panic!()
        };
        assert_eq!(
            (
                request_id.as_str(),
                tool_name.as_str(),
                suggestions.len(),
                *decision
            ),
            ("r1", "Write", 1, None)
        );

        let input = json!({"file_path":"/a/b.txt"});
        let allow = permission_response("r1", Decision::AllowSession, &input, suggestions);
        assert_eq!(allow["type"], "control_response");
        assert_eq!(allow["response"]["request_id"], "r1");
        assert_eq!(allow["response"]["response"]["behavior"], "allow");
        assert_eq!(
            allow["response"]["response"]["updatedPermissions"][0]["mode"],
            "acceptEdits"
        );
        let deny = permission_response("r1", Decision::Deny, &input, &[]);
        assert_eq!(deny["response"]["response"]["behavior"], "deny");
        // Other control requests are not ours to show.
        assert_eq!(
            parse_stream_line(
                r#"{"type":"control_request","request_id":"x","request":{"subtype":"other"}}"#
            ),
            Parsed::default()
        );
    }

    #[test]
    fn noise_is_ignored() {
        assert_eq!(
            parse_stream_line("Last login: Sat Nov 8"),
            Parsed::default()
        );
        assert_eq!(
            parse_stream_line(r#"{"type":"rate_limit_event"}"#),
            Parsed::default()
        );
    }

    #[test]
    fn a_stopped_turn_reads_as_a_notice() {
        let line = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#;
        assert!(
            matches!(&parse_transcript(line)[..], [ChatItem::Notice { text }] if text == "Stopped.")
        );
    }

    #[test]
    fn transcript_keeps_real_turns_only() {
        let t = [
            json!({"type":"queue-operation"}),
            json!({"type":"user","isSidechain":false,"message":{"content":"Say PONG"}}),
            json!({"type":"user","isMeta":true,"message":{"content":"Caveat: hidden"}}),
            json!({"type":"user","message":{"content":"<command-name>/clear</command-name>"}}),
            json!({"type":"attachment"}),
            json!({"type":"assistant","isSidechain":false,"message":{"content":[{"type":"text","text":"PONG"}]}}),
            json!({"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"subagent"}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        assert_eq!(
            parse_transcript(&t),
            vec![
                ChatItem::User {
                    text: "Say PONG".into()
                },
                ChatItem::Text {
                    text: "PONG".into()
                },
                ChatItem::ToolResult {
                    tool_use_id: "t".into(),
                    content: "ok".into(),
                    is_error: false
                },
            ]
        );
    }

    #[test]
    fn finds_transcript_in_any_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("-a-b")).unwrap();
        fs::create_dir_all(dir.path().join("-c-d")).unwrap();
        fs::write(dir.path().join("-c-d/abc.jsonl"), "{}").unwrap();
        assert_eq!(
            transcript_path_in(dir.path(), "abc"),
            Some(dir.path().join("-c-d/abc.jsonl"))
        );
        assert_eq!(transcript_path_in(dir.path(), "zzz"), None);
    }
}

#[cfg(test)]
mod tail_tests {
    use super::*;

    #[test]
    fn a_long_transcript_is_read_from_its_end_on_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let line = |n: usize| format!(r#"{{"type":"user","message":{{"role":"user","content":"message {n} {}"}}}}"#, "x".repeat(200));
        let text: String = (0..500).map(|n| line(n) + "\n").collect();
        std::fs::write(&path, &text).unwrap();

        // Small budget: the start is cut, the cut lands on a line, and the end is kept.
        let (items, truncated) = read_tail(&path, 4096).unwrap();
        assert!(truncated);
        assert!(!items.is_empty() && items.len() < 500);
        let last = format!("{:?}", items.last().unwrap());
        assert!(last.contains("message 499"), "{last}");

        // A budget larger than the file reads all of it.
        let (all, truncated) = read_tail(&path, 10_000_000).unwrap();
        assert!(!truncated);
        assert_eq!(all.len(), 500);
    }
}
