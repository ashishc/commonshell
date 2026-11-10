//! The local stack (FalkorDB + Graphiti MCP in Docker Compose) and the
//! Claude Code wiring for agent sessions. The compose file, Graphiti config
//! and env template are compiled into the binary and written to
//! `~/.pathfinder/memory/`, so Pathfinder stays one download.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::{Config, Feature, Features};

pub const COMPOSE: &str = include_str!("../../../memory/docker-compose.yml");
pub const GRAPHITI_CONFIG: &str = include_str!("../../../memory/graphiti-config.yaml");
pub const ENV_EXAMPLE: &str = include_str!("../../../memory/.env.example");

/// The rule every agent session follows (also in the project's CLAUDE.md).
pub const RULE: &str = "Learning memory. At the start of every session, load relevant learnings from the memory graph \
before acting. Before ending a session, record what worked and what didn't as new episodes — approach taken, outcome, \
and why — in the correct space: private by default, team only for learnings the whole team should reuse.";

/// [`RULE`] when the memory graph is turned off: learnings come from the local ledger.
pub const RULE_LOCAL: &str = "Learning memory. At the start of every session, use the learnings recalled for this \
project before acting. Before ending a session, record what worked and what didn't — approach taken, outcome, and \
why — in the correct space: private by default, team only for learnings the whole team should reuse.";

/// How the rule is carried out in a Pathfinder agent session, for the
/// features that are on (empty when none of them are).
pub fn agent_note(f: Features) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let memory = f.on(Feature::Recall) || f.on(Feature::PromptRecall) || f.on(Feature::MemoryTools);
    if memory {
        parts.push("Pathfinder learning memory is on for this session.");
    }
    match (f.on(Feature::Recall), f.on(Feature::PromptRecall)) {
        (true, true) => parts.push(
            "Learnings recalled for this project arrive as context when the session starts and with your first prompt.",
        ),
        (true, false) => {
            parts.push("Learnings recalled for this project arrive as context when the session starts.")
        }
        (false, true) => parts.push("Learnings recalled for your task arrive as context with your first prompt."),
        (false, false) => {}
    }
    if f.on(Feature::MemoryTools) {
        // Searching needs the graph (see `Features::tool_on`).
        if f.on(Feature::MemoryGraph) {
            parts.push("Search for more learnings with the pathfinder memory_search tool.");
        }
        parts.push(
            "Record a learning with the pathfinder memory_record tool (kind: worked, failed, decision or \
environment; space: private unless the whole team should reuse it).",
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
        format!("{rule}\n\n{body}")
    } else {
        body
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

/// MCP servers for an agent session: only Pathfinder's own server. It
/// records learnings (`memory_record`) and searches the local Graphiti graph
/// (`memory_search`), so the session carries no Graphiti server instructions
/// or tool list in every request, and has no way to write to or delete from
/// the graph behind the ledger's back.
pub fn mcp_config(pf_bin: &Path) -> serde_json::Value {
    json!({
        "mcpServers": {
            "pathfinder": {"type": "stdio", "command": pf_bin, "args": ["mcp"]},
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
    })
}

/// Files and arguments that turn a `claude` launch into a Pathfinder agent session.
pub struct AgentLaunch {
    pub args: Vec<String>,
    pub note: String,
}

/// Write the session config next to the stack and return the `claude` arguments.
pub fn agent_launch(cfg: &Config, pf_bin: &Path) -> Result<AgentLaunch> {
    install(cfg)?;
    let mcp = cfg.home.join("claude-mcp.json");
    let settings = cfg.home.join("claude-settings.json");
    std::fs::write(&mcp, serde_json::to_string_pretty(&mcp_config(pf_bin))?)?;
    std::fs::write(
        &settings,
        serde_json::to_string_pretty(&claude_settings(pf_bin))?,
    )?;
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
        let note = agent_note(Features::default());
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
        assert_eq!(agent_note(f), "");
        f.set(Feature::Library, true);
        assert!(!agent_note(f).contains(RULE));

        let mut f = Features::default();
        f.set(Feature::MemoryGraph, false);
        let note = agent_note(f);
        assert!(note.starts_with(RULE_LOCAL));
        assert!(!note.contains("memory graph") && !note.contains("memory_search"));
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
    }
}
