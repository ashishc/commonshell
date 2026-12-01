//! Kiro's own terminal UI (`kiro-cli chat`) as a Commonshell agent: a Kiro
//! agent profile with Commonshell's MCP server (learning memory, library),
//! its note as the prompt, and recall hooks, written to `~/.kiro/agents/`
//! and picked with `--agent`. Chat mode needs none of this: ACP hands the
//! same servers and note to every session (see `acp`).
//!
//! The profile inherits Kiro's default resources (steering, skills,
//! AGENTS.md) and the person's `mcp.json` servers, so it adds to their Kiro
//! setup instead of replacing it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::acp::McpServer;

/// The profile's name, as `kiro-cli chat --agent` takes it.
pub const AGENT: &str = "commonshell";

/// `~/.kiro/agents`, Kiro CLI's global agent directory.
pub fn agents_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".kiro/agents"))
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The profile: every tool, the person's MCP servers plus Commonshell's,
/// the note as prompt, and recall when a session starts and with each prompt.
pub fn profile(note: &str, mcp: &[McpServer]) -> Value {
    let servers: serde_json::Map<String, Value> = mcp
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                json!({"command": s.command, "args": s.args, "env": {"CS_AGENT_ENGINE": "kiro"}}),
            )
        })
        .collect();
    // Commonshell's own server runs `cs`; the hooks run it too.
    let hooks: Vec<Value> = mcp
        .iter()
        .find(|s| s.name == "commonshell")
        .map(|s| {
            let cs = quote(&s.command);
            // After a compaction the summary replaces the recalled learnings: recall them again.
            [
                ("commonshell-recall", "SessionStart", "session-start"),
                ("commonshell-task-recall", "UserPromptSubmit", "prompt"),
                ("commonshell-recall-after-compact", "PostCompact", "session-start"),
            ]
                .into_iter()
                .map(|(name, trigger, event)| {
                    json!({"name": name, "trigger": trigger,
                        "action": {"type": "command", "command": format!("{cs} memory hook {event} --plain")}})
                })
                .collect()
        })
        .unwrap_or_default();
    let mut p = json!({
        "name": AGENT,
        "description": "Kiro with Commonshell's learning memory: what worked and failed on this project, recalled each session.",
        "prompt": note,
        "tools": ["*"],
        "includeMcpJson": true,
        "mcpServers": servers,
        "hooks": hooks,
    });
    // Memory reads and writes never need a prompt (as for Claude).
    if mcp.iter().any(|s| s.name == "commonshell") {
        p["permissions"] = json!({"rules": [{"capability": "mcp", "effect": "allow", "match": [
            "commonshell/memory_record", "commonshell/memory_search",
            "commonshell/library_search", "commonshell/library_read", "commonshell/library_list",
        ]}]});
    }
    p
}

/// Write the profile to `dir/commonshell.json` unless it is there already
/// (atomically, so a Kiro starting meanwhile never reads half a file).
pub fn install_in(dir: &Path, profile: &Value) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let path = dir.join(format!("{AGENT}.json"));
    let body = serde_json::to_string_pretty(profile)?;
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        let tmp = dir.join(format!(".{AGENT}.json.tmp"));
        std::fs::write(&tmp, &body)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

/// Bring the profile in `dir` that a version before the rename wrote up to
/// date: its MCP server, permission rules, hooks and variables under their
/// new names, and the `cs` command for the old one ([`crate::legacy::CLI`]). Run at start-up; does nothing
/// once done (or when there is no profile). `Ok(true)` when it rewrote it.
pub fn migrate_in(dir: &Path) -> Result<bool> {
    let path = dir.join(format!("{AGENT}.json"));
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(false);
    };
    let mut p: Value = serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
    if !migrate_profile(&mut p) {
        return Ok(false);
    }
    install_in(dir, &p)?;
    Ok(true)
}

/// [`migrate_in`] on a parsed profile; `true` when anything changed.
fn migrate_profile(p: &mut Value) -> bool {
    use crate::legacy;
    let before = p.clone();
    // The launcher `.../bin/<old name>` became `.../bin/cs` (the old one stays an alias for now).
    let old_cli = format!("/{}", legacy::CLI);
    let cli = |s: &str| match s.strip_suffix(&old_cli) {
        Some(dir) => format!("{dir}/cs"),
        None => s.to_string(),
    };
    if let Some(servers) = p.get_mut("mcpServers").and_then(Value::as_object_mut) {
        if let Some(mut ours) = servers.remove(legacy::MCP_SERVER) {
            if let Some(cmd) = ours.get("command").and_then(Value::as_str) {
                ours["command"] = json!(cli(cmd));
            }
            if let Some(env) = ours.get_mut("env").and_then(Value::as_object_mut) {
                let old: Vec<String> = env.keys().filter(|k| legacy::new_env_name(k).is_some()).cloned().collect();
                for k in old {
                    let v = env.remove(&k).expect("listed");
                    env.entry(legacy::new_env_name(&k).expect("listed")).or_insert(v);
                }
            }
            servers.entry("commonshell").or_insert(ours);
        }
    }
    let old_rule = format!("{}/", legacy::MCP_SERVER);
    for rule in p.pointer_mut("/permissions/rules").and_then(Value::as_array_mut).into_iter().flatten() {
        for m in rule.get_mut("match").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(tool) = m.as_str().and_then(|s| s.strip_prefix(&old_rule)) {
                *m = json!(format!("commonshell/{tool}"));
            }
        }
    }
    // Hook commands: `'<dir>/<old name>' memory hook <event> --plain`.
    let old_hook = format!("/{}' memory hook ", legacy::CLI);
    for hook in p.get_mut("hooks").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(cmd) = hook.pointer("/action/command").and_then(Value::as_str)
            && cmd.contains(&old_hook)
        {
            hook["action"]["command"] = json!(cmd.replacen(&old_hook, "/cs' memory hook ", 1));
        }
    }
    *p != before
}

/// `kiro-cli chat` arguments with the profile picked, unless the person
/// already chose an agent themselves.
pub fn with_agent(args: &[String]) -> Vec<String> {
    let mut out = args.to_vec();
    if !args.iter().any(|a| a == "--agent" || a.starts_with("--agent=")) {
        out.extend(["--agent".to_string(), AGENT.to_string()]);
    }
    out
}

/// `kiro-cli chat` arguments that pick up this tab's own conversation again
/// (`--resume-id`), unless the person already chose what to resume.
pub fn with_resume(args: &[String], session: Option<&str>) -> Vec<String> {
    let mut out = args.to_vec();
    let chosen = args.iter().any(|a| {
        matches!(a.as_str(), "-r" | "--resume" | "--resume-picker") || a.starts_with("--resume-id")
    });
    if let Some(id) = session.filter(|_| !chosen) {
        out.extend(["--resume-id".to_string(), id.to_string()]);
    }
    out
}

/// A conversation Kiro saved for a folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub id: String,
    pub updated: chrono::DateTime<chrono::Utc>,
}

/// Kiro's saved conversations from `kiro-cli chat --list-sessions -f json`.
pub fn parse_sessions(json: &str) -> Vec<Saved> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    v.as_array()
        .into_iter()
        .flatten()
        .flat_map(|cwd| cwd["sessions"].as_array().cloned().unwrap_or_default())
        .filter_map(|s| {
            Some(Saved {
                id: s["sessionId"].as_str()?.to_string(),
                updated: s["updatedAt"].as_str()?.parse().ok()?,
            })
        })
        .collect()
}

/// The conversations Kiro has saved for `cwd` (none if it can't say).
pub fn saved_sessions(bin: &Path, cwd: &Path, path_env: &std::ffi::OsStr) -> Vec<Saved> {
    crate::spawn::no_window(&mut std::process::Command::new(bin))
        .args(["chat", "--list-sessions", "-f", "json"])
        .current_dir(cwd)
        .env("PATH", path_env)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| parse_sessions(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// The conversation a Kiro launched at `since` started: the newest one
/// touched since then that no other tab has.
pub fn new_session(saved: &[Saved], since: chrono::DateTime<chrono::Utc>, taken: &[String]) -> Option<String> {
    saved
        .iter()
        .filter(|s| s.updated >= since && !taken.contains(&s.id))
        .max_by_key(|s| s.updated)
        .map(|s| s.id.clone())
}

/// What session lists show of a conversation Kiro saved.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    /// Kiro's own title for it (none while it is still "New Session").
    pub title: Option<String>,
    /// The first thing the person asked.
    pub first_prompt: Option<String>,
    /// Unix seconds of its last change.
    pub last_active: Option<u64>,
}

/// A saved Kiro conversation, from `~/.kiro/sessions/<folder>/<id>/`.
pub fn conversation(id: &str) -> Option<Conversation> {
    conversation_in(&std::env::home_dir()?.join(".kiro/sessions"), id)
}

pub fn conversation_in(root: &Path, id: &str) -> Option<Conversation> {
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return None;
    }
    let dir = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path().join(id))
        .find(|d| d.join("session.json").is_file())?;
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("session.json")).ok()?).ok()?;
    let title = meta["title"]
        .as_str()
        .filter(|t| !t.is_empty() && *t != "New Session")
        .map(str::to_string);
    let last_active = meta["lastModifiedAt"]
        .as_str()
        .and_then(|t| t.parse::<chrono::DateTime<chrono::Utc>>().ok())
        .map(|t| t.timestamp().max(0) as u64);
    Some(Conversation { title, first_prompt: first_prompt(&dir.join("messages.jsonl")), last_active })
}

/// The first user message in a Kiro `messages.jsonl`, on one line. Stops reading at it.
fn first_prompt(messages: &Path) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(messages).ok()?;
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains("\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v["payload"]["type"] != "user" {
            continue;
        }
        let text = match &v["payload"]["content"] {
            Value::String(t) => t.clone(),
            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" "),
            _ => continue,
        };
        let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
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

/// In Yolo mode, Kiro's own UI never asks: every tool trusted, and the
/// workspace too (for this launch). Flags the person passed stay as they are.
pub fn with_yolo(args: &[String], yolo: bool) -> Vec<String> {
    let mut out = args.to_vec();
    if !yolo {
        return out;
    }
    let has = |f: &str| args.iter().any(|a| a == f || a.starts_with(&format!("{f}=")));
    if !has("--trust-all-tools") && !has("-a") && !has("--trust-tools") {
        out.push("--trust-all-tools".into());
    }
    if !has("--trust-workspace") {
        out.push("--trust-workspace".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs() -> McpServer {
        McpServer { name: "commonshell".into(), command: "/Apps/Common shell/cs".into(), args: vec!["mcp".into()] }
    }

    #[test]
    fn profile_carries_memory_server_note_and_recall_hooks() {
        let p = profile("MEMORY RULE", &[cs()]);
        assert_eq!(p["name"], AGENT);
        assert_eq!(p["prompt"], "MEMORY RULE");
        assert_eq!(p["includeMcpJson"], true);
        assert_eq!(p["mcpServers"]["commonshell"]["args"], json!(["mcp"]));
        assert_eq!(p["mcpServers"]["commonshell"]["env"]["CS_AGENT_ENGINE"], "kiro");
        let hooks = p["hooks"].as_array().unwrap();
        assert_eq!(hooks.len(), 3);
        assert_eq!(hooks[2]["trigger"], "PostCompact");
        assert_eq!(hooks[0]["trigger"], "SessionStart");
        assert_eq!(hooks[0]["action"]["command"], "'/Apps/Common shell/cs' memory hook session-start --plain");
        assert_eq!(hooks[1]["trigger"], "UserPromptSubmit");
        assert!(p["permissions"]["rules"][0]["match"].as_array().unwrap().contains(&json!("commonshell/memory_record")));
        // No Commonshell server: no hooks to run, nothing to pre-approve.
        let bare = profile("note", &[]);
        assert!(bare["hooks"].as_array().unwrap().is_empty() && bare.get("permissions").is_none());
    }

    #[test]
    fn a_profile_from_before_the_rename_is_brought_up_to_date() {
        use crate::legacy::{CLI, MCP_SERVER};
        let server = McpServer { name: "commonshell".into(), command: "/Apps/C/cs".into(), args: vec!["mcp".into()] };
        let new = profile("note", &[server]);
        // The same profile as a version before the rename wrote it.
        let text = serde_json::to_string(&new)
            .unwrap()
            .replace("\"commonshell\":", &format!("\"{MCP_SERVER}\":"))
            .replace("commonshell/", &format!("{MCP_SERVER}/"))
            .replace("/Apps/C/cs", &format!("/Apps/C/{CLI}"))
            .replace("CS_AGENT_ENGINE", "PF_AGENT_ENGINE"); // rename:keep
        assert!(text.contains(MCP_SERVER) && !text.contains("/cs'"), "{text}");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("commonshell.json"), &text).unwrap();
        assert!(migrate_in(dir.path()).unwrap());
        let migrated: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("commonshell.json")).unwrap()).unwrap();
        assert_eq!(migrated, new);
        assert!(!migrate_in(dir.path()).unwrap(), "only once");
        assert!(!migrate_in(&dir.path().join("none")).unwrap(), "no profile, nothing to do");
    }

    #[test]
    fn install_writes_once_and_agent_is_picked_unless_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let p = profile("n", &[cs()]);
        let path = install_in(dir.path(), &p).unwrap();
        let first = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        install_in(dir.path(), &p).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), first, "unchanged file not rewritten");
        let back: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back, p);

        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(with_agent(&s(&["chat"])), s(&["chat", "--agent", AGENT]));
        assert_eq!(with_agent(&s(&["chat", "--agent", "mine"])), s(&["chat", "--agent", "mine"]));
        assert_eq!(with_agent(&s(&["chat", "--agent=mine"])), s(&["chat", "--agent=mine"]));
        assert_eq!(with_yolo(&s(&["chat"]), false), s(&["chat"]));
        assert_eq!(with_yolo(&s(&["chat"]), true), s(&["chat", "--trust-all-tools", "--trust-workspace"]));
        assert_eq!(with_yolo(&s(&["chat", "--trust-tools=read"]), true), s(&["chat", "--trust-tools=read", "--trust-workspace"]));
    }

    #[test]
    fn a_tab_resumes_its_own_conversation() {
        let args: Vec<String> = vec!["chat".into()];
        assert_eq!(with_resume(&args, Some("sess_1")), ["chat", "--resume-id", "sess_1"]);
        assert_eq!(with_resume(&args, None), ["chat"]);
        let own: Vec<String> = vec!["chat".into(), "--resume".into()];
        assert_eq!(with_resume(&own, Some("sess_1")), own);
    }

    #[test]
    fn a_new_tab_finds_the_conversation_it_started() {
        let json = r#"[{"cwd":"/w","sessions":[
            {"sessionId":"sess_old","updatedAt":"2026-11-18T19:00:00.000Z"},
            {"sessionId":"sess_mine","updatedAt":"2026-11-18T19:05:28.876Z"},
            {"sessionId":"sess_other_tab","updatedAt":"2026-11-18T19:05:30.000Z"}],"complete":true}]"#;
        let saved = parse_sessions(json);
        assert_eq!(saved.len(), 3);
        let since = "2026-11-18T19:05:00Z".parse().unwrap();
        assert_eq!(new_session(&saved, since, &["sess_other_tab".into()]).as_deref(), Some("sess_mine"));
        assert_eq!(new_session(&saved, "2026-11-18T20:00:00Z".parse().unwrap(), &[]), None);
        assert!(parse_sessions("not json").is_empty());
    }

    #[test]
    fn saved_conversations_give_a_title_first_prompt_and_time() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("ecbac375510ee918/sess_1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("session.json"),
            r#"{"id":"sess_1","title":"Fix The Dropdown","lastModifiedAt":"2026-11-17T22:24:59.816Z"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("messages.jsonl"),
            concat!(
                r#"{"payload":{"type":"agent_note","content":"<session_context>"}}"#, "\n",
                r#"{"payload":{"type":"user","content":"Fix the\n  dropdown, it is cut"}}"#, "\n",
                r#"{"payload":{"type":"user","content":"later"}}"#, "\n",
            ),
        )
        .unwrap();
        let c = conversation_in(root.path(), "sess_1").unwrap();
        assert_eq!(c.title.as_deref(), Some("Fix The Dropdown"));
        assert_eq!(c.first_prompt.as_deref(), Some("Fix the dropdown, it is cut"));
        assert_eq!(c.last_active, Some(1794954299));
        assert!(conversation_in(root.path(), "sess_missing").is_none());
        assert!(conversation_in(root.path(), "../x").is_none());
        std::fs::write(dir.join("session.json"), r#"{"title":"New Session"}"#).unwrap();
        assert_eq!(conversation_in(root.path(), "sess_1").unwrap().title, None);
    }
}
