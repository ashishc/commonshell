//! The local stack (FalkorDB + Graphiti MCP in Docker Compose) and the
//! Claude Code wiring for agent sessions. The compose file, Graphiti config
//! and env template are compiled into the binary and written to
//! `~/.pathfinder/memory/`, so Commonshell stays one download.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::{Config, Feature, Features};

pub const COMPOSE: &str = include_str!("../../../memory/docker-compose.yml");
pub const GRAPHITI_CONFIG: &str = include_str!("../../../memory/graphiti-config.yaml");
pub const ENV_EXAMPLE: &str = include_str!("../../../memory/.env.example");

/// The rule every agent session follows (also in the project's CLAUDE.md).
pub const RULE: &str = "Learning memory. Be proactive with it. At the start of every session, load the learnings \
recalled for this project and search the memory graph for anything about the task they don't already cover. While you \
work, record each thing that worked, failed or was decided as soon as you know it: approach taken, outcome, and why. \
Don't save them all for the end, since a session can close when it goes idle. Store them in the correct space: private \
by default, team only for learnings the whole team should reuse.";

/// [`RULE`] when the memory graph is turned off: learnings come from the local ledger.
pub const RULE_LOCAL: &str = "Learning memory. Be proactive with it. At the start of every session, use the learnings \
recalled for this project and search for anything about the task they don't already cover. While you work, record each \
thing that worked, failed or was decided as soon as you know it: approach taken, outcome, and why. Don't save them all \
for the end, since a session can close when it goes idle. Store them in the correct space: private by default, team \
only for learnings the whole team should reuse.";

/// How every agent session works with the user, whatever features are on: act on
/// the most likely reading of a request instead of asking first.
pub const INTENT: &str = "Working with the user. Work out what they want from the request and the conversation, \
and act on the most likely reading without asking first; say in your reply which reading you took, so they can \
redirect you. Ask only when you are blocked: an action that deletes data or is hard to undo, accepting a legal \
agreement, entering credentials, spending money, or publishing something outside this machine. When you must \
ask, ask once, with all your questions together.";

/// How the rule is carried out in a Commonshell agent session, for the
/// features that are on (empty when none of them are).
pub fn agent_note(f: Features) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let memory = f.on(Feature::Recall) || f.on(Feature::PromptRecall) || f.on(Feature::MemoryTools);
    if memory {
        parts.push("Commonshell learning memory is on for this session.");
    }
    match (f.on(Feature::Recall), f.on(Feature::PromptRecall)) {
        (true, true) => parts.push(
            "Learnings recalled for this project arrive as context when the session starts and, for each new task, \
with the prompt.",
        ),
        (true, false) => {
            parts.push("Learnings recalled for this project arrive as context when the session starts.")
        }
        (false, true) => parts.push("Learnings recalled for your task arrive as context with each prompt."),
        (false, false) => {}
    }
    if f.on(Feature::Recall) || f.on(Feature::PromptRecall) {
        parts.push(
            "Follow the user's guidance in them (how they want things done) unless they say otherwise; guidance never \
permits a destructive action without asking. Research recalled as proven is a dated answer: answer from it, citing \
its date and source, instead of looking the same thing up again, unless the user asks for a fresh check or it \
doesn't cover the question. When a recalled procedure gives a verify command, run it to check your work.",
        );
    }
    if f.on(Feature::MemoryTools) {
        parts.push(
            "When the user tells you how they want something done, or corrects how you did it, record that right \
away with memory_record (kind decision, starting \"User guidance: \") so later tasks follow it.",
        );
        parts.push(
            "Search for more learnings with the pathfinder memory_search tool before you start on anything the \
recalled ones don't cover, and again when a task moves into an area you haven't looked at this session.",
        );
        parts.push(
            "Record a learning with the pathfinder memory_record tool the moment you know it (kind: worked, failed, \
decision or environment; space: private unless the whole team should reuse it; for one that failed, give why and what \
to do instead). Don't wait to be asked, and don't wait for the end of the session.",
        );
    }
    if f.on(Feature::Library) {
        parts.push(
            "The team library holds files and codebases your team shared: find things with library_search and open \
them with library_read (files download on first read).",
        );
    }
    let body = parts.join(" ");
    let rule = if f.on(Feature::MemoryGraph) {
        RULE
    } else {
        RULE_LOCAL
    };
    if memory {
        format!("{rule}\n\n{body}\n\n{INTENT}")
    } else if body.is_empty() {
        INTENT.to_string()
    } else {
        format!("{body}\n\n{INTENT}")
    }
}

/// Write the stack files (refreshed from this binary each time) and, the
/// first time only, `.env` from the template.
pub fn install(cfg: &Config) -> Result<()> {
    std::fs::create_dir_all(&cfg.home)?;
    std::fs::write(cfg.home.join("docker-compose.yml"), COMPOSE)?;
    std::fs::write(cfg.home.join("graphiti-config.yaml"), GRAPHITI_CONFIG)?;
    if !cfg.env_file.exists() {
        std::fs::write(&cfg.env_file, ENV_EXAMPLE)?;
        restrict(&cfg.env_file)?;
    }
    Ok(())
}

/// `.env` holds keys: owner-only.
fn restrict(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn compose(cfg: &Config) -> Command {
    let mut c = compose_command();
    c.arg("-p")
        .arg(&cfg.stack_name)
        .arg("-f")
        .arg(cfg.home.join("docker-compose.yml"))
        .arg("--env-file")
        .arg(&cfg.env_file)
        .current_dir(&cfg.home);
    c
}

/// `docker compose` when the plugin is installed (Docker Desktop), else the
/// standalone `docker-compose` (Homebrew + Colima).
fn compose_command() -> Command {
    let docker = find_bin("docker");
    let has_plugin = Command::new(&docker)
        .args(["compose", "version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if has_plugin {
        let mut c = Command::new(docker);
        c.arg("compose");
        c
    } else {
        Command::new(find_bin("docker-compose"))
    }
}

/// A tool on the login PATH (apps started from Finder lack Homebrew's).
fn find_bin(name: &str) -> PathBuf {
    [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/Applications/Docker.app/Contents/Resources/bin",
    ]
    .iter()
    .map(|d| PathBuf::from(d).join(name))
    .find(|p| p.is_file())
    .unwrap_or_else(|| PathBuf::from(name))
}

/// Start the stack and wait (bounded) for both healthchecks.
pub fn up(cfg: &Config) -> Result<()> {
    install(cfg)?;
    let status = compose(cfg)
        .args(["up", "-d", "--wait", "--wait-timeout", "180"])
        .status()
        .context("could not run `docker compose` (is Docker or Colima installed and running?)")?;
    if !status.success() {
        bail!("docker compose up failed ({status})");
    }
    Ok(())
}

pub fn down(cfg: &Config) -> Result<()> {
    let status = compose(cfg)
        .arg("down")
        .status()
        .context("could not run `docker compose`")?;
    if !status.success() {
        bail!("docker compose down failed ({status})");
    }
    Ok(())
}

pub fn ps(cfg: &Config) -> Result<String> {
    let out = compose(cfg)
        .args([
            "ps",
            "--format",
            "table {{.Service}}\t{{.Status}}\t{{.Ports}}",
        ])
        .output()?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// MCP servers for an agent session: only Commonshell's own server. It
/// records learnings (`memory_record`) and searches the local Graphiti graph
/// (`memory_search`), so the session carries no Graphiti server instructions
/// or tool list in every request, and has no way to write to or delete from
/// the graph behind the ledger's back.
pub fn mcp_config(pf_bin: &Path) -> serde_json::Value {
    json!({
        "mcpServers": {
            "pathfinder": {"type": "stdio", "command": pf_bin, "args": ["mcp"], "alwaysLoad": true},
        }
    })
}

fn quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', r"'\''"))
}

/// Claude Code settings for an agent session: the recall and write-back
/// hooks, and permissions so memory works without prompts in chat mode
/// (and, should a Graphiti server be configured elsewhere, so episodes are not
/// added to the graph behind the ledger's back).
pub fn claude_settings(pf_bin: &Path) -> serde_json::Value {
    let pf = quote(pf_bin);
    let hook = |event: &str, timeout: u32| json!([{"hooks": [{"type": "command", "command": format!("{pf} memory hook {event}"), "timeout": timeout}]}]);
    json!({
        "hooks": {
            "SessionStart": hook("session-start", 20),
            "UserPromptSubmit": hook("prompt", 15),
            "SessionEnd": hook("session-end", 10),
            // Research is kept when each turn ends (tabs stay open for days).
            "Stop": hook("stop", 20),
            // Grading answers safe permission prompts in terminal tabs.
            "PermissionRequest": hook("permission", 5),
            // Earlier research is used instead of looking the same thing up again
            // (web search and fetch, curl/wget, web-fetch helper agents).
            "PreToolUse": [{"matcher": "WebSearch|WebFetch|Bash|Agent|Task", "hooks": [{"type": "command",
                "command": format!("{pf} memory hook research"), "timeout": 10}]}],
        },
        "permissions": {
            "allow": [
                "mcp__pathfinder__memory_record",
                "mcp__pathfinder__memory_search",
                "mcp__pathfinder__library_search",
                "mcp__pathfinder__library_read",
                "mcp__pathfinder__library_list",
            ],
            "deny": [
                "mcp__graphiti__add_memory",
                "mcp__graphiti__delete_episode",
                "mcp__graphiti__delete_entity_edge",
                "mcp__graphiti__clear_graph",
            ],
        },
        // Keep the prompt cache warm and the prefix stable: an hour-long cache
        // (tabs sit idle between tasks), no wake-ups or suggestion requests that
        // spend tokens nobody asked for, and messages from other Claude sessions
        // held rather than injected (Commonshell's agents talk over ACP, and the
        // app strips the messaging socket from tabs).
        "promptCacheTtl": "1h",
        "promptSuggestionEnabled": false,
        "crossSessionInbound": "hold",
        "env": {
            "CLAUDE_CODE_PROMPT_CACHE_TTL": "1h",
            "CLAUDE_CODE_GOAL_CHECKIN_MINUTES": "0",
        },
    })
}

/// Files and arguments that turn a `claude` launch into a Commonshell agent session.
pub struct AgentLaunch {
    pub args: Vec<String>,
    pub note: String,
}

/// Write `body` to `<stem>-<hash>.json` in `dir`, unless it is there already:
/// a running tab keeps reading the file it was started with, and Claude Code
/// reloads settings files that change, so one is never rewritten under it
/// (that would change its hooks mid-session and break its prompt cache).
fn write_fixed(dir: &Path, stem: &str, body: &str) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(body.as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("{stem}-{hash}.json"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body) {
        let tmp = dir.join(format!(".{stem}-{hash}.tmp"));
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

/// Write the session config next to the stack and return the `claude` arguments.
pub fn agent_launch(cfg: &Config, pf_bin: &Path) -> Result<AgentLaunch> {
    install(cfg)?;
    let mcp = write_fixed(&cfg.home, "claude-mcp", &serde_json::to_string_pretty(&mcp_config(pf_bin))?)?;
    let settings = write_fixed(&cfg.home, "claude-settings", &serde_json::to_string_pretty(&claude_settings(pf_bin))?)?;
    Ok(AgentLaunch {
        args: vec![
            "--mcp-config".into(),
            mcp.display().to_string(),
            "--settings".into(),
            settings.display().to_string(),
        ],
        note: agent_note(cfg.features),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_binds_to_localhost_only() {
        for line in COMPOSE
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("- \"") && l.contains(':'))
        {
            if line.contains("${") && line.contains("_PORT") {
                assert!(
                    line.starts_with("- \"127.0.0.1:"),
                    "port not bound to localhost: {line}"
                );
            }
        }
        assert!(!COMPOSE.contains("0.0.0.0:"));
    }

    #[test]
    fn agent_sessions_reach_the_graph_only_through_pathfinder() {
        let m = mcp_config(Path::new("/bin/pf"));
        let servers = m["mcpServers"].as_object().unwrap();
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["pathfinder"]);
        assert_eq!(servers["pathfinder"]["alwaysLoad"], true);
        let mut f = Features::default();
        f.set(Feature::MemoryGraph, true);
        let note = agent_note(f);
        assert!(
            note.starts_with(RULE) && note.contains("memory_search") && !note.contains("graphiti")
        );
    }

    #[test]
    fn the_note_names_only_features_that_are_on() {
        let mut f = Features::default();
        f.set(Feature::MemoryTools, false);
        let note = agent_note(f);
        assert!(note.contains("library_search") && !note.contains("memory_record"));
        for x in Feature::ALL {
            f.set(x, false);
        }
        assert_eq!(agent_note(f), INTENT);
        f.set(Feature::Library, true);
        assert!(!agent_note(f).contains(RULE));

        // The default: the graph is off, and search is local.
        let note = agent_note(Features::default());
        assert!(note.starts_with(RULE_LOCAL));
        assert!(!note.contains("memory graph") && note.contains("memory_search"));
    }

    #[test]
    fn settings_quote_the_binary_and_deny_raw_writes() {
        let s = claude_settings(Path::new("/Apps/It's here/pf"));
        let cmd = s["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert_eq!(cmd, r"'/Apps/It'\''s here/pf' memory hook session-start");
        assert!(
            s["permissions"]["deny"]
                .as_array()
                .unwrap()
                .contains(&json!("mcp__graphiti__add_memory"))
        );
        assert_eq!(s["env"]["CLAUDE_CODE_PROMPT_CACHE_TTL"], "1h");
        assert_eq!(s["env"]["CLAUDE_CODE_GOAL_CHECKIN_MINUTES"], "0");
        assert_eq!((s["crossSessionInbound"].as_str(), s["promptSuggestionEnabled"].as_bool()), (Some("hold"), Some(false)));
    }

    #[test]
    fn a_running_tab_s_settings_file_never_changes() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let a = agent_launch(&cfg, Path::new("/bin/pf")).unwrap();
        let b = agent_launch(&cfg, Path::new("/bin/pf")).unwrap();
        assert_eq!(a.args, b.args, "the same settings, the same file");
        let first = std::fs::read_to_string(&a.args[3]).unwrap();
        // Different hooks (another pf) go to a new file; the old one is left as it was.
        let c = agent_launch(&cfg, Path::new("/other/pf")).unwrap();
        assert_ne!(a.args[3], c.args[3]);
        assert_eq!(std::fs::read_to_string(&a.args[3]).unwrap(), first);
    }
}
