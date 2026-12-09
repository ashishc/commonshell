//! Antigravity (`agy`) as a Commonshell agent: writes the `commonshell` plugin
//! (`~/.gemini/config/plugins/commonshell/`) with a primary custom agent
//! (`agents/commonshell.md`), Commonshell lifecycle hooks (`hooks.json`), and
//! ensures `commonshell` is registered in `~/.gemini/config/mcp_config.json`.
//!
//! Works in both terminal mode (`agy --agent commonshell`) and chat mode
//! (`agy acp --agent commonshell`), giving Antigravity exact parity with Claude.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::acp::McpServer;
use crate::chat::ChatItem;

/// The custom agent's name, passed via `--agent`.
pub const AGENT: &str = "commonshell";

/// `~/.gemini/config` (or `AGY_CONFIG_DIR` in tests).
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("AGY_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".gemini/config")))
}

/// `~/.gemini/config/plugins/commonshell`.
pub fn plugin_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("plugins").join(AGENT))
}

/// `~/.gemini/antigravity-cli/brain`, where CLI conversations store transcripts.
pub fn cli_brain_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".gemini/antigravity-cli/brain"))
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn write_if_changed(path: &Path, body: &str) -> Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() == Some(body) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(".{name}.tmp"));
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Build `hooks.json` pointing at the `cs` binary from `mcp`.
pub fn hooks_json(mcp: &[McpServer]) -> Option<Value> {
    let cs = mcp.iter().find(|s| s.name == "commonshell").map(|s| quote(&s.command))?;
    let cmd = |event: &str, timeout: u32| {
        json!({
            "type": "command",
            "command": format!("{cs} memory hook {event} --antigravity"),
            "timeout": timeout,
        })
    };
    Some(json!({
        "commonshell": {
            "SessionStart": [cmd("session-start", 20)],
            "PreInvocation": [cmd("prompt", 15)],
            "PreToolUse": [{
                "matcher": "*",
                "hooks": [cmd("research", 10)],
            }],
            "PostToolUse": [{
                "matcher": "*",
                "hooks": [cmd("tool-failure", 10)],
            }],
            "Stop": [cmd("stop", 20)],
        }
    }))
}

/// Build the `agents/commonshell.md` custom agent definition.
pub fn agent_markdown(note: &str) -> String {
    let body = if note.trim().is_empty() {
        "You are Commonshell agent running on Antigravity. Use learning memory (`memory_search`, `memory_record`) and the team library (`library_search`, `library_read`).".to_string()
    } else {
        note.trim().to_string()
    };
    format!(
        "---\n\
         name: {AGENT}\n\
         description: \"Antigravity with Commonshell's learning memory, browser testing, and team library.\"\n\
         mainAgent: true\n\
         subagent: false\n\
         inheritCustomizations: true\n\
         tools: [read_file, edit_file, write_file, run_command, manage_task, search_web, invoke_subagent, define_subagent, manage_subagents, send_message, ask_question, schedule, update_focus, update_steps]\n\
         ---\n\n\
         {body}\n"
    )
}

/// Write/update the `commonshell` plugin inside `plugin_dir` (`~/.gemini/config/plugins/commonshell`).
pub fn install_in(plugin_dir: &Path, note: &str, mcp: &[McpServer]) -> Result<PathBuf> {
    let manifest = json!({
        "name": AGENT,
        "displayName": "Commonshell",
        "version": "1.0.0",
        "description": "Antigravity as a Commonshell agent: learning memory, browser testing, and team library.",
        "suggestedPrompts": [
            "Recall what we learned on this project and check the repo status",
            "Search the team library for relevant design specs",
            "Run the project's tests and fix any failures"
        ]
    });
    write_if_changed(
        &plugin_dir.join("plugin.json"),
        &serde_json::to_string_pretty(&manifest)?,
    )?;
    write_if_changed(&plugin_dir.join("agents/commonshell.md"), &agent_markdown(note))?;
    if let Some(hooks) = hooks_json(mcp) {
        write_if_changed(
            &plugin_dir.join("hooks.json"),
            &serde_json::to_string_pretty(&hooks)?,
        )?;
    }
    Ok(plugin_dir.to_path_buf())
}

/// Ensure `config_dir/mcp_config.json` has `commonshell` pointing at `cs`,
/// preserving any other servers the user configured (e.g. `local-llm`, `analite`).
pub fn ensure_mcp_in(config_dir: &Path, mcp: &[McpServer]) -> Result<()> {
    let Some(ours) = mcp.iter().find(|s| s.name == "commonshell") else {
        return Ok(());
    };
    let path = config_dir.join("mcp_config.json");
    // A file we can't read as JSON is the person's to fix: replacing it would lose their servers.
    let mut root: Value = match std::fs::read_to_string(&path) {
        Ok(s) if s.trim().is_empty() => json!({}),
        Ok(s) => serde_json::from_str(&s).with_context(|| format!("read {}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    };
    if !root.is_object() || root.get("mcpServers").is_some_and(|v| !v.is_object() && !v.is_null()) {
        anyhow::bail!("{} isn't in the expected format", path.display());
    }
    if !root.get("mcpServers").is_some_and(Value::is_object) {
        root["mcpServers"] = json!({});
    }
    let desired = json!({
        "command": ours.command,
        "args": ours.args,
        "disabled": false,
    });
    if root["mcpServers"]["commonshell"] != desired {
        root["mcpServers"]["commonshell"] = desired;
        write_if_changed(&path, &serde_json::to_string_pretty(&root)?)?;
    }
    Ok(())
}

/// Add `--agent commonshell` unless the caller already specified `--agent`.
pub fn with_agent(args: &[String]) -> Vec<String> {
    let mut out = args.to_vec();
    if !args.iter().any(|a| a == "--agent" || a.starts_with("--agent=")) {
        out.extend(["--agent".to_string(), AGENT.to_string()]);
    }
    out
}

/// In Yolo mode, skip permission prompts (`--dangerously-skip-permissions`).
pub fn with_yolo(args: &[String], yolo: bool) -> Vec<String> {
    let mut out = args.to_vec();
    if yolo && !args.iter().any(|a| a == "--dangerously-skip-permissions") {
        out.push("--dangerously-skip-permissions".into());
    }
    out
}

/// Resume this tab's Antigravity conversation (`--conversation <id>`), unless
/// the user already passed a resume/continue flag.
pub fn with_resume(args: &[String], session: Option<&str>) -> Vec<String> {
    let mut out = args.to_vec();
    let chosen = args.iter().any(|a| {
        matches!(a.as_str(), "-c" | "--continue" | "-r" | "--resume" | "--conversation")
            || a.starts_with("--conversation=")
            || a.starts_with("--resume=")
    });
    if let Some(id) = session.filter(|_| !chosen) {
        out.extend(["--conversation".to_string(), id.to_string()]);
    }
    out
}

/// Saved conversations found under `brain_dir`, as `(id, modified_time)`.
pub fn saved_sessions_in(brain_dir: &Path) -> Vec<(String, std::time::SystemTime)> {
    let Ok(entries) = std::fs::read_dir(brain_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.to_string();
            let transcript = e.path().join(".system_generated/logs/transcript.jsonl");
            let modified = std::fs::metadata(&transcript)
                .or_else(|_| e.metadata())
                .ok()?
                .modified()
                .ok()?;
            Some((id, modified))
        })
        .collect()
}

/// The conversation an Antigravity terminal tab started since `since`, not
/// already owned by another tab.
pub fn new_session(
    saved: &[(String, std::time::SystemTime)],
    since: std::time::SystemTime,
    taken: &[String],
) -> Option<String> {
    saved
        .iter()
        .filter(|(id, m)| *m >= since && !taken.contains(id))
        .max_by_key(|(_, m)| *m)
        .map(|(id, _)| id.clone())
}

/// What session lists show of a saved Antigravity conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub first_prompt: Option<String>,
    pub last_active: Option<u64>,
}

/// A saved Antigravity conversation from `~/.gemini/{antigravity-cli,antigravity,antigravity-ide}/brain/<id>/`.
pub fn conversation(id: &str) -> Option<Conversation> {
    let home = std::env::home_dir()?;
    conversation_in(&home.join(".gemini"), id)
}

pub fn conversation_in(gemini_dir: &Path, id: &str) -> Option<Conversation> {
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return None;
    }
    let transcript = ["antigravity-cli", "antigravity", "antigravity-ide"]
        .into_iter()
        .map(|sub| gemini_dir.join(sub).join("brain").join(id).join(".system_generated/logs/transcript.jsonl"))
        .find(|p| p.is_file())?;
    let last_active = std::fs::metadata(&transcript)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Some(Conversation {
        first_prompt: first_prompt(&transcript),
        last_active,
    })
}

/// The transcript of conversation `id`; where the CLI will write it if it has none yet.
pub fn transcript_path(id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return None;
    }
    let gemini = std::env::home_dir()?.join(".gemini");
    let at = |sub: &str| gemini.join(sub).join("brain").join(id).join(".system_generated/logs/transcript.jsonl");
    ["antigravity-cli", "antigravity", "antigravity-ide"]
        .into_iter()
        .map(at)
        .find(|p| p.is_file())
        .or_else(|| Some(at("antigravity-cli")))
}

/// A `transcript.jsonl` as chat items: what the person said, Antigravity's
/// replies (not its thinking), and its tool calls with their results.
///
/// Calls have no ids. The result of a step's nth call is the nth step after
/// it, so a call is named by the step its result will be.
pub fn parse_transcript(text: &str) -> Vec<ChatItem> {
    let mut items = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let step = v["step_index"].as_u64().unwrap_or_default();
        let content = v["content"].as_str().unwrap_or_default();
        match v["type"].as_str() {
            Some("USER_INPUT") => {
                let text = user_request(content).trim();
                if !text.is_empty() {
                    items.push(ChatItem::User { text: text.to_string() });
                }
            }
            Some("PLANNER_RESPONSE") => {
                if !content.trim().is_empty() {
                    items.push(ChatItem::Text { text: content.to_string() });
                }
                for (n, call) in (1..).zip(v["tool_calls"].as_array().into_iter().flatten()) {
                    let (name, input) = tool_call(call);
                    items.push(ChatItem::ToolUse { id: format!("agy-{}", step + n), name, input });
                }
            }
            // RUNNING is a command that went on in the background: its call is over.
            Some("GENERIC") if v["status"] != "PENDING" => {
                let body = content
                    .lines()
                    .skip_while(|l| l.starts_with("Created At: ") || l.starts_with("Completed At: "))
                    .collect::<Vec<_>>()
                    .join("\n");
                items.push(ChatItem::ToolResult {
                    tool_use_id: format!("agy-{step}"),
                    content: body,
                    is_error: v["status"] == "ERROR",
                });
            }
            _ => {}
        }
    }
    items
}

/// A call's name and input, with the fields the chat and Files views read
/// (`path`, `command`, `_kind`).
fn tool_call(call: &Value) -> (String, Value) {
    let tool = call["name"].as_str().unwrap_or("tool");
    let mut input = json!({});
    for (k, v) in call["args"].as_object().into_iter().flatten() {
        // Arguments are JSON inside strings: `"Path": "\"/a/b\""`.
        let v = v.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| v.clone());
        let key = match k.as_str() {
            "Path" => "path",
            "CommandLine" => "command",
            other => other,
        };
        input[key] = v;
    }
    let kind = match tool {
        "run_command" => Some("execute"),
        "read_file" => Some("read"),
        "edit_file" | "write_file" => Some("edit"),
        "search_web" => Some("fetch"),
        _ => None,
    };
    if let Some(kind) = kind {
        input["_kind"] = json!(kind);
    }
    let name = input["toolSummary"].as_str().filter(|s| !s.is_empty()).unwrap_or(tool).to_string();
    (name, input)
}

/// What the person typed, without the `<USER_REQUEST>` wrapper and metadata around it.
fn user_request(raw: &str) -> &str {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let rest = &raw[start + "<USER_REQUEST>".len()..];
        match rest.find("</USER_REQUEST>") {
            Some(end) => &rest[..end],
            None => rest,
        }
    } else {
        raw.split("<ADDITIONAL_METADATA>").next().unwrap_or(raw)
    }
}

/// Strip `<USER_REQUEST>` wrappers and clip to one line.
pub fn clean_prompt_line(raw: &str) -> String {
    user_request(raw).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first_prompt(transcript: &Path) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(transcript).ok()?;
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains("\"USER_INPUT\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v["type"] != "USER_INPUT" {
            continue;
        }
        let one_line = clean_prompt_line(v["content"].as_str().unwrap_or_default());
        if one_line.is_empty() {
            continue;
        }
        let mut short: String = one_line.chars().take(160).collect();
        if short.len() < one_line.len() {
            short.push('…');
        }
        return Some(short);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs() -> McpServer {
        McpServer {
            name: "commonshell".into(),
            command: "/Apps/Common shell/cs".into(),
            args: vec!["mcp".into()],
        }
    }

    #[test]
    fn a_transcript_reads_as_chat() {
        let lines = [
            json!({"step_index": 0, "type": "USER_INPUT", "status": "DONE",
                "content": "<USER_REQUEST>\nfix it\nplease\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\ntime\n</ADDITIONAL_METADATA>"}),
            json!({"step_index": 1, "type": "SYSTEM_MESSAGE", "status": "DONE", "content": "hook"}),
            json!({"step_index": 2, "type": "PLANNER_RESPONSE", "status": "DONE", "thinking": "hmm", "tool_calls": [
                {"name": "read_file", "args": {"Path": "\"/w/a.rs\"", "StartLine": "1"}},
                {"name": "run_command", "args": {"CommandLine": "\"ls -la\"", "toolSummary": "\"List files\""}}]}),
            json!({"step_index": 3, "type": "GENERIC", "status": "ERROR", "content": "Created At: x\nCompleted At: y\nno such file"}),
            json!({"step_index": 4, "type": "GENERIC", "status": "DONE", "content": "Created At: x\nCompleted At: y\na.rs"}),
            json!({"step_index": 5, "type": "PLANNER_RESPONSE", "status": "DONE", "content": "Done."}),
        ];
        let text = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let got = serde_json::to_value(parse_transcript(&text)).unwrap();
        assert_eq!(got.as_array().unwrap().len(), 6, "{got:#}");
        assert_eq!(got[0]["text"], "fix it\nplease");
        assert_eq!(got[1]["input"], json!({"path": "/w/a.rs", "StartLine": 1, "_kind": "read"}));
        assert_eq!((&got[2]["name"], &got[2]["input"]["command"]), (&json!("List files"), &json!("ls -la")));
        assert_eq!((&got[3]["tool_use_id"], &got[3]["is_error"]), (&got[1]["id"], &json!(true)));
        assert_eq!((&got[4]["tool_use_id"], &got[4]["content"]), (&got[2]["id"], &json!("a.rs")));
        assert_eq!(got[5]["text"], "Done.");
    }

    #[test]
    fn installs_plugin_agent_and_hooks_matching_claude() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/commonshell");
        install_in(&plugin, "MEMORY RULE", &[cs()]).unwrap();

        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(plugin.join("plugin.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["name"], "commonshell");

        let agent = std::fs::read_to_string(plugin.join("agents/commonshell.md")).unwrap();
        assert!(agent.contains("name: commonshell"));
        assert!(agent.contains("mainAgent: true"));
        assert!(agent.contains("edit_file") && agent.contains("run_command"));
        assert!(agent.contains("MEMORY RULE"));

        let hooks: Value =
            serde_json::from_str(&std::fs::read_to_string(plugin.join("hooks.json")).unwrap())
                .unwrap();
        assert_eq!(
            hooks["commonshell"]["SessionStart"][0]["command"],
            "'/Apps/Common shell/cs' memory hook session-start --antigravity"
        );
        assert_eq!(
            hooks["commonshell"]["PreInvocation"][0]["command"],
            "'/Apps/Common shell/cs' memory hook prompt --antigravity"
        );
        assert_eq!(
            hooks["commonshell"]["PreToolUse"][0]["hooks"][0]["command"],
            "'/Apps/Common shell/cs' memory hook research --antigravity"
        );
        assert_eq!(
            hooks["commonshell"]["PostToolUse"][0]["hooks"][0]["command"],
            "'/Apps/Common shell/cs' memory hook tool-failure --antigravity"
        );
        assert_eq!(
            hooks["commonshell"]["Stop"][0]["command"],
            "'/Apps/Common shell/cs' memory hook stop --antigravity"
        );
    }

    #[test]
    fn ensure_mcp_preserves_existing_servers() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("mcp_config.json"),
            r#"{"mcpServers":{"analite":{"command":"node","args":["a.js"]}}}"#,
        )
        .unwrap();
        ensure_mcp_in(dir.path(), &[cs()]).unwrap();
        let cfg: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("mcp_config.json")).unwrap())
                .unwrap();
        assert_eq!(cfg["mcpServers"]["analite"]["command"], "node");
        assert_eq!(cfg["mcpServers"]["commonshell"]["command"], "/Apps/Common shell/cs");
    }

    #[test]
    fn ensure_mcp_leaves_a_file_it_cannot_read_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp_config.json");
        for text in ["{ // mine\n \"mcpServers\": {} }", "[]", r#"{"mcpServers":[1]}"#] {
            std::fs::write(&path, text).unwrap();
            assert!(ensure_mcp_in(dir.path(), &[cs()]).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }

    #[test]
    fn arg_helpers_pick_agent_yolo_and_resume() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(with_agent(&s(&[])), s(&["--agent", "commonshell"]));
        assert_eq!(with_agent(&s(&["acp"])), s(&["acp", "--agent", "commonshell"]));
        assert_eq!(with_agent(&s(&["--agent", "other"])), s(&["--agent", "other"]));
        assert_eq!(with_yolo(&s(&[]), true), s(&["--dangerously-skip-permissions"]));
        assert_eq!(with_yolo(&s(&[]), false), s(&[]));
        assert_eq!(
            with_agent(&with_yolo(&s(&["agy", "acp"]), true)),
            s(&["agy", "acp", "--dangerously-skip-permissions", "--agent", "commonshell"])
        );
        assert_eq!(
            with_agent(&with_yolo(&s(&["agy", "acp"]), false)),
            s(&["agy", "acp", "--agent", "commonshell"])
        );
        assert_eq!(with_resume(&s(&[]), Some("c1")), s(&["--conversation", "c1"]));
        assert_eq!(with_resume(&s(&["-c"]), Some("c1")), s(&["-c"]));
    }

    #[test]
    fn reads_antigravity_saved_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("antigravity-cli/brain/conv-1/.system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(
            logs.join("transcript.jsonl"),
            r#"{"step_index":0,"type":"USER_INPUT","content":"<USER_REQUEST>\nFix  the\n  build\n</USER_REQUEST>"}"#,
        )
        .unwrap();
        let c = conversation_in(dir.path(), "conv-1").unwrap();
        assert_eq!(c.first_prompt.as_deref(), Some("Fix the build"));
        assert!(c.last_active.is_some());
    }
}
