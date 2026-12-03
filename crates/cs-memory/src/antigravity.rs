//! Antigravity hooks and transcript normalization, giving Antigravity sessions
//! the exact same learning-memory behavior as Claude Code.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Config;
use crate::hooks::HookInput;

/// Whether a hook stdin JSON payload came from Antigravity (`agy`).
pub fn is_antigravity_payload(v: &Value) -> bool {
    v.get("conversationId").is_some()
        || v.get("toolCall").is_some()
        || v.get("hookEventName").is_some()
}

/// Strip Antigravity's `<USER_REQUEST>` / `<ADDITIONAL_METADATA>` wrappers.
pub fn clean_user_request(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let rest = &raw[start + "<USER_REQUEST>".len()..];
        let body = match rest.find("</USER_REQUEST>") {
            Some(end) => &rest[..end],
            None => rest,
        };
        return body.trim().to_string();
    }
    raw.split("<ADDITIONAL_METADATA>")
        .next()
        .unwrap_or(raw)
        .trim()
        .to_string()
}

fn cwd_from_payload(v: &Value) -> Option<String> {
    v["cwd"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            v["workspacePaths"]
                .as_array()?
                .first()?
                .as_str()
                .map(|p| p.strip_prefix("file://").unwrap_or(p).to_string())
        })
}

/// Latest `USER_INPUT` `(step_index, cleaned_text)` in an Antigravity transcript.
fn latest_user_input(transcript_path: Option<&str>) -> Option<(u64, String)> {
    let path = transcript_path?;
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["type"] == "USER_INPUT" {
            let step = v["step_index"].as_u64().unwrap_or(0);
            let content = clean_user_request(v["content"].as_str().unwrap_or_default());
            return Some((step, content));
        }
    }
    None
}

/// Parse an Antigravity hook stdin JSON payload into [`HookInput`].
pub fn parse_hook_input(v: &Value) -> HookInput {
    let session_id = v["conversationId"]
        .as_str()
        .or_else(|| v["session_id"].as_str())
        .unwrap_or_default()
        .to_string();
    let transcript_path = v["transcriptPath"]
        .as_str()
        .or_else(|| v["transcript_path"].as_str())
        .map(String::from);
    let cwd = cwd_from_payload(v);
    let prompt = v["lastUserInput"]
        .as_str()
        .map(clean_user_request)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            latest_user_input(transcript_path.as_deref())
                .map(|(_, text)| text)
                .filter(|s| !s.is_empty())
        });
    HookInput {
        session_id,
        transcript_path,
        cwd,
        prompt,
        source: None,
    }
}

/// Antigravity fires `PreInvocation` before every model step in a turn.
/// Only run prompt-level recall, guidance capture, and grading once per user turn.
pub fn should_run_prompt(cfg: &Config, input: &HookInput, raw: &Value) -> bool {
    if input.session_id.is_empty() {
        return false;
    }
    let marker = if let Some((step, _)) = latest_user_input(input.transcript_path.as_deref()) {
        format!("step:{step}")
    } else if raw["invocationNum"].as_u64() <= Some(1) {
        let initial = raw["initialNumSteps"].as_u64().unwrap_or(0);
        let prompt = input.prompt.as_deref().unwrap_or_default();
        format!("init:{initial}:{prompt}")
    } else {
        return false;
    };
    let path = cfg
        .cache_dir()
        .join("agy-turn")
        .join(format!("{}.txt", crate::config::sanitize_id(&input.session_id)));
    if std::fs::read_to_string(&path).ok().as_deref() == Some(marker.as_str()) {
        return false;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, marker);
    true
}

fn hint_path(cfg: &Config, session_id: &str) -> PathBuf {
    cfg.cache_dir()
        .join("agy-hint")
        .join(format!("{}.txt", crate::config::sanitize_id(session_id)))
}

/// Store a failure hint from `PostToolUse` so the immediately following
/// `PreInvocation` step injects it to the model.
pub fn save_pending_hint(cfg: &Config, session_id: &str, hint: &str) {
    if session_id.is_empty() || hint.trim().is_empty() {
        return;
    }
    let path = hint_path(cfg, session_id);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, hint);
}

/// Take and clear any pending failure hint for `session_id`.
pub fn take_pending_hint(cfg: &Config, session_id: &str) -> Option<String> {
    if session_id.is_empty() {
        return None;
    }
    let path = hint_path(cfg, session_id);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Format system context blocks into Antigravity's `injectSteps` stdout JSON.
pub fn inject_steps_json(texts: &[String]) -> Option<String> {
    let non_empty: Vec<&str> = texts.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if non_empty.is_empty() {
        return None;
    }
    Some(
        json!({
            "injectSteps": [
                {
                    "systemMessage": {
                        "systemMessage": non_empty.join("\n\n")
                    }
                }
            ]
        })
        .to_string(),
    )
}

/// Convert an Antigravity `PreToolUse` / `PostToolUse` payload into Claude's
/// `tool_name` / `tool_input` JSON shape. Returns `(normalized, is_run_command)`.
pub fn normalize_tool_call(raw: &Value) -> Option<(Value, bool)> {
    let tc = raw.get("toolCall")?;
    let name = tc["name"].as_str()?;
    let args = &tc["args"];
    let session_id = raw["conversationId"]
        .as_str()
        .or_else(|| raw["session_id"].as_str())
        .unwrap_or_default();
    let cwd = cwd_from_payload(raw).unwrap_or_default();
    let perm = if std::env::var("CS_PERMISSION_MODE").as_deref() == Ok("bypassPermissions")
        || raw["permission_mode"] == "bypassPermissions"
    {
        "bypassPermissions"
    } else {
        "default"
    };
    let (tool_name, tool_input, is_run_command) = match name {
        "search_web" => (
            "WebSearch",
            json!({"query": args["query"].as_str().unwrap_or_default()}),
            false,
        ),
        "run_command" => (
            "Bash",
            json!({"command": args["CommandLine"].as_str().unwrap_or_default()}),
            true,
        ),
        "invoke_subagent" => (
            "Agent",
            json!({
                "prompt": args["Prompt"].as_str().unwrap_or_default(),
                "subagent_type": args["TypeName"].as_str().unwrap_or_default(),
            }),
            false,
        ),
        other => (other, args.clone(), false),
    };
    Some((
        json!({
            "session_id": session_id,
            "cwd": cwd,
            "tool_use_id": tc["id"].as_str().unwrap_or("agy_call"),
            "tool_name": tool_name,
            "tool_input": tool_input,
            "permission_mode": perm,
        }),
        is_run_command,
    ))
}

/// Translate a Claude-format `PreToolUse` reply (`research` or `trim`) into
/// Antigravity's `PreToolUse` JSON contract.
pub fn format_pre_tool_reply(reply: &Value, is_run_command: bool) -> Value {
    let h = &reply["hookSpecificOutput"];
    if h["permissionDecision"] == "deny" {
        return json!({
            "decision": "deny",
            "reason": h["permissionDecisionReason"].as_str().unwrap_or_default(),
        });
    }
    if is_run_command && let Some(cmd) = h["updatedInput"]["command"].as_str() {
        return json!({
            "decision": "allow",
            "overwrite": {"CommandLine": cmd},
        });
    }
    if let Some(ctx) = h["additionalContext"].as_str() {
        return json!({
            "decision": "allow",
            "reason": ctx,
        });
    }
    json!({"decision": "allow"})
}

/// Unquote JSON-encoded string arguments stored in Antigravity transcripts
/// (e.g., `"\"ls -la\""` -> `"ls -la"`).
fn unwrap_arg(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str::<String>(s)
            .ok()
            .filter(|_| s.starts_with('"') && s.ends_with('"'))
            .map(Value::String)
            .unwrap_or_else(|| Value::String(s.clone())),
        other => other.clone(),
    }
}

/// Detect whether `raw` is an Antigravity `transcript.jsonl` file.
pub fn is_antigravity_transcript(raw: &str) -> bool {
    for line in raw.lines().take(5) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            return false;
        };
        return v.get("step_index").is_some()
            || matches!(
                v["type"].as_str(),
                Some("USER_INPUT" | "PLANNER_RESPONSE" | "GENERIC")
            );
    }
    false
}

/// Extract exit status failure from an Antigravity `run_command` result.
fn generic_is_error(content: &str) -> bool {
    for line in content.lines().take(10) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Command exited with code ") {
            let code_str = rest.trim_end_matches('.');
            if let Ok(code) = code_str.parse::<i32>() {
                return code != 0;
            }
        }
    }
    false
}

/// Convert an Antigravity `transcript.jsonl` string into Claude Code JSONL shape
/// so research extraction, procedure learning, grading, and write-back work
/// identically across both agents.
pub fn normalize_transcript(raw: &str) -> Cow<'_, str> {
    if !is_antigravity_transcript(raw) {
        return Cow::Borrowed(raw);
    }
    let mut out = Vec::new();
    let mut pending_ids: VecDeque<String> = VecDeque::new();
    for raw_line in raw.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw_line) else {
            continue;
        };
        let ts = v["created_at"].as_str().unwrap_or_default();
        let step = v["step_index"].as_u64().unwrap_or(0);
        match v["type"].as_str() {
            Some("USER_INPUT") => {
                let text = clean_user_request(v["content"].as_str().unwrap_or_default());
                if !text.is_empty() {
                    out.push(
                        json!({
                            "type": "user",
                            "timestamp": ts,
                            "message": {"content": text},
                        })
                        .to_string(),
                    );
                }
            }
            Some("PLANNER_RESPONSE") => {
                let mut blocks = Vec::new();
                if let Some(text) = v["content"].as_str().filter(|t| !t.trim().is_empty()) {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                for (idx, tc) in v["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let raw_name = tc["name"].as_str().unwrap_or_default();
                    let args = &tc["args"];
                    let id = format!("agy_{step}_{idx}");
                    let (name, input) = match raw_name {
                        "run_command" => {
                            let cmd = unwrap_arg(&args["CommandLine"]);
                            ("Bash", json!({"command": cmd}))
                        }
                        "search_web" => {
                            let q = unwrap_arg(&args["query"]);
                            ("WebSearch", json!({"query": q}))
                        }
                        "edit_file" | "write_file" => {
                            let p = unwrap_arg(&args["Path"]);
                            let mapped = if raw_name == "edit_file" {
                                "Edit"
                            } else {
                                "Write"
                            };
                            (mapped, json!({"file_path": p}))
                        }
                        "read_file" => {
                            let p = unwrap_arg(&args["Path"]);
                            ("Read", json!({"file_path": p}))
                        }
                        "invoke_subagent" => {
                            let p = unwrap_arg(&args["Prompt"]);
                            let st = unwrap_arg(&args["TypeName"]);
                            ("Agent", json!({"prompt": p, "subagent_type": st}))
                        }
                        other => (other, args.clone()),
                    };
                    pending_ids.push_back(id.clone());
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": input,
                    }));
                }
                if !blocks.is_empty() {
                    out.push(
                        json!({
                            "type": "assistant",
                            "timestamp": ts,
                            "message": {"content": blocks},
                        })
                        .to_string(),
                    );
                }
            }
            Some("GENERIC") => {
                let content = v["content"].as_str().unwrap_or_default();
                let is_error = generic_is_error(content);
                let tool_use_id = pending_ids
                    .pop_front()
                    .unwrap_or_else(|| format!("agy_res_{step}"));
                out.push(
                    json!({
                        "type": "user",
                        "timestamp": ts,
                        "message": {
                            "content": [{
                                "type": "tool_result",
                                "tool_use_id": tool_use_id,
                                "is_error": is_error,
                                "content": content,
                            }]
                        },
                    })
                    .to_string(),
                );
            }
            _ => {}
        }
    }
    Cow::Owned(out.join("\n"))
}

/// Find an Antigravity transcript (`~/.gemini/{antigravity-cli,antigravity,antigravity-ide}/brain/<id>/.system_generated/logs/transcript.jsonl`).
pub fn find_transcript(session_id: &str) -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    find_transcript_in(&home.join(".gemini"), session_id)
}

pub fn find_transcript_in(gemini_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if session_id.is_empty() || session_id.contains('/') || session_id.contains("..") {
        return None;
    }
    for sub in ["antigravity-cli", "antigravity", "antigravity-ide"] {
        let p = gemini_dir
            .join(sub)
            .join("brain")
            .join(session_id)
            .join(".system_generated/logs/transcript.jsonl");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_antigravity_hook_payload_and_strips_user_request_tags() {
        let payload = json!({
            "conversationId": "conv-123",
            "workspacePaths": ["/Users/kiyaan/code/app"],
            "transcriptPath": "/tmp/transcript.jsonl",
            "lastUserInput": "<USER_REQUEST>\nFix the login bug\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\ntime\n</ADDITIONAL_METADATA>",
            "cwd": "/Users/kiyaan/code/app",
            "hookEventName": "PreInvocation"
        });
        assert!(is_antigravity_payload(&payload));
        let input = parse_hook_input(&payload);
        assert_eq!(input.session_id, "conv-123");
        assert_eq!(input.cwd.as_deref(), Some("/Users/kiyaan/code/app"));
        assert_eq!(input.prompt.as_deref(), Some("Fix the login bug"));
        assert_eq!(input.transcript_path.as_deref(), Some("/tmp/transcript.jsonl"));
    }

    #[test]
    fn normalizes_tool_calls_and_formats_pre_tool_replies() {
        let raw = json!({
            "conversationId": "c1",
            "cwd": "/repo",
            "toolCall": {"id": "call_1", "name": "run_command", "args": {"CommandLine": "cargo test"}},
            "permission_mode": "bypassPermissions"
        });
        let (norm, is_cmd) = normalize_tool_call(&raw).unwrap();
        assert!(is_cmd);
        assert_eq!(norm["tool_name"], "Bash");
        assert_eq!(norm["tool_input"]["command"], "cargo test");

        let rewritten = format_pre_tool_reply(
            &json!({"hookSpecificOutput": {"updatedInput": {"command": "( set -o pipefail; cargo test )"}}}),
            true,
        );
        assert_eq!(rewritten["decision"], "allow");
        assert_eq!(rewritten["overwrite"]["CommandLine"], "( set -o pipefail; cargo test )");

        let denied = format_pre_tool_reply(
            &json!({"hookSpecificOutput": {"permissionDecision": "deny", "permissionDecisionReason": "use saved"}}),
            false,
        );
        assert_eq!(denied, json!({"decision": "deny", "reason": "use saved"}));
    }

    #[test]
    fn normalizes_antigravity_transcript_for_research_and_procedures() {
        let agy = [
            json!({"step_index": 0, "type": "USER_INPUT", "created_at": "2026-12-01T10:00:00Z", "content": "<USER_REQUEST>\nHow do I test?\n</USER_REQUEST>"}).to_string(),
            json!({"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-12-01T10:00:01Z", "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "\"cargo test --old\""}},
                {"name": "search_web", "args": {"query": "\"rust testing\""}}
            ]}).to_string(),
            json!({"step_index": 2, "type": "GENERIC", "created_at": "2026-12-01T10:00:02Z", "content": "Command exited with code 1.\nerror: unknown flag --old"}).to_string(),
            json!({"step_index": 3, "type": "GENERIC", "created_at": "2026-12-01T10:00:03Z", "content": "Search results..."}).to_string(),
            json!({"step_index": 4, "type": "PLANNER_RESPONSE", "created_at": "2026-12-01T10:00:04Z", "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "\"cargo test\""}}
            ]}).to_string(),
            json!({"step_index": 5, "type": "GENERIC", "created_at": "2026-12-01T10:00:05Z", "content": "Command exited with code 0.\nok"}).to_string(),
            json!({"step_index": 6, "type": "PLANNER_RESPONSE", "created_at": "2026-12-01T10:00:06Z", "content": "Run `cargo test` instead of `--old`; Rust tests pass with the standard cargo test command and no extra flags."}).to_string(),
        ].join("\n");

        let norm = normalize_transcript(&agy);
        let procs = crate::procedure::extract(&norm);
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].failed, "cargo test --old");
        assert_eq!(procs[0].steps, ["cargo test"]);

        let res = crate::research::extract(&norm, "c1", Some("app"));
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].queries, ["rust testing"]);
    }

    #[test]
    fn prompt_dedup_runs_once_per_user_step() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("transcript.jsonl");
        std::fs::write(
            &t,
            json!({"step_index": 0, "type": "USER_INPUT", "content": "<USER_REQUEST>\nhi\n</USER_REQUEST>"}).to_string(),
        )
        .unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let input = HookInput {
            session_id: "s1".into(),
            transcript_path: Some(t.display().to_string()),
            prompt: Some("hi".into()),
            ..Default::default()
        };
        let raw = json!({"invocationNum": 1});
        assert!(should_run_prompt(&cfg, &input, &raw));
        assert!(!should_run_prompt(&cfg, &input, &json!({"invocationNum": 2})));
        std::fs::write(
            &t,
            [
                json!({"step_index": 0, "type": "USER_INPUT", "content": "<USER_REQUEST>\nhi\n</USER_REQUEST>"}).to_string(),
                json!({"step_index": 3, "type": "USER_INPUT", "content": "<USER_REQUEST>\nnext\n</USER_REQUEST>"}).to_string(),
            ]
            .join("\n"),
        )
        .unwrap();
        assert!(should_run_prompt(&cfg, &input, &json!({"invocationNum": 1})));
    }
}
