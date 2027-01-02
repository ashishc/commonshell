//! The local stack (FalkorDB + Graphiti MCP in Docker Compose) and the
//! Claude Code wiring for agent sessions. The compose file, Graphiti config
//! and env template are compiled into the binary and written to
//! `~/.commonshell/memory/`, so Commonshell stays one download.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::{Config, Feature, Features};

pub const COMPOSE: &str = include_str!("../../../memory/docker-compose.yml");
pub const GRAPHITI_CONFIG: &str = include_str!("../../../memory/graphiti-config.yaml");
pub const ENV_EXAMPLE: &str = include_str!("../../../memory/.env.example");

/// The rule every agent session follows (also in the project's CLAUDE.md).
/// Kept short and byte-stable: it is in every request's cached prefix.
pub const RULE: &str = "Learning memory. Use the learnings recalled for this project, and search the memory graph \
for anything the task needs that they don't cover. Record each thing that worked, failed or was decided as soon as you \
know it (approach, outcome, why), not at the end: a session can close when it goes idle. Leave out `space` unless \
the user asked to share it with the team (team) or it must stay on this machine (private).";

/// [`RULE`] when the memory graph is turned off: learnings come from the local ledger.
pub const RULE_LOCAL: &str = "Learning memory. Use the learnings recalled for this project, and search them for \
anything the task needs that they don't cover. Record each thing that worked, failed or was decided as soon as you \
know it (approach, outcome, why), not at the end: a session can close when it goes idle. Leave out `space` unless \
the user asked to share it with the team (team) or it must stay on this machine (private).";

/// How every agent session works with the user and on code, whatever features
/// are on: act on the most likely reading of a request instead of asking first,
/// then work in small, checked steps with lean context (what the best coding
/// agents' guidance agrees on: read first, verify with the project's own
/// checks, change approach after repeated failures, keep tool output short).
pub const INTENT: &str = "Working with the user. Act on the most likely reading of a request without asking first, \
and say which reading you took so they can redirect you. Ask only when blocked: deleting data or anything hard to undo, \
accepting a legal agreement, entering credentials, spending money, or publishing outside this machine; then ask once, \
with all your questions together.

Working on code. Read the code you will change and follow its conventions. Make the smallest change that does the \
job, without unrequested refactors. Never commit or push directly to main: put every change on a branch and open \
a pull request. Check it with the project's own build, tests or linter, and fix what fails before \
you report. If an approach fails twice, stop and rethink it instead of retrying. Keep context lean: search rather than \
read whole files, and trim long command output (tail, grep). Finish with what changed, how you checked it, and what is \
left.";

/// How the rule is carried out in a Commonshell agent session, for the
/// features that are on (empty when none of them are).
pub fn agent_note(f: Features) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let memory = f.on(Feature::Recall) || f.on(Feature::PromptRecall) || f.on(Feature::MemoryTools);
    match (f.on(Feature::Recall), f.on(Feature::PromptRecall)) {
        (true, true) => parts.push("Learnings arrive as context when the session starts and with each new task."),
        (true, false) => parts.push("Learnings arrive as context when the session starts."),
        (false, true) => parts.push("Learnings for your task arrive as context with each prompt."),
        (false, false) => {}
    }
    if f.on(Feature::Recall) || f.on(Feature::PromptRecall) {
        parts.push(
            "Follow the user guidance in them unless the user says otherwise; it never permits a destructive action \
without asking. Research recalled as proven is a dated answer: use it, citing its date and source, instead of looking \
it up again, unless the user wants a fresh check or it doesn't cover the question. Run any verify command a recalled \
procedure gives. When the recalled learnings already settle a decision, decide from them and act: don't ask it back \
and don't ask permission for it. Ask only when nothing recalled covers the decision and it is consequential.",
        );
    }
    if f.on(Feature::MemoryTools) {
        parts.push(
            "Search with the memory_search tool before work the recalled learnings don't cover, and again \
when the task moves to a new area. Record with memory_record (kind worked, failed, decision or environment; for a \
failure, why and what to do instead) without waiting to be asked. When the user says how they want something done or \
corrects you, record it at once as kind decision starting \"User guidance: \". Record what the code can't tell the \
next session: the fix for a specific error, a non-obvious command, a decision and its reason.",
        );
    }
    if f.on(Feature::Library) {
        parts.push(
            "The team library holds files and codebases your team shared: find them with library_search, open them \
with library_read.",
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
    cs_core::platform::owner_only(path)?;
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
    let has_plugin = cs_core::platform::no_window(&mut Command::new(&docker))
        .args(["compose", "version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if has_plugin {
        let mut c = Command::new(docker);
        cs_core::platform::no_window(&mut c);
        c.arg("compose");
        c
    } else {
        let mut c = Command::new(find_bin("docker-compose"));
        cs_core::platform::no_window(&mut c);
        c
    }
}

/// A tool on the login PATH (apps started from Finder lack Homebrew's).
fn find_bin(name: &str) -> PathBuf {
    [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/Applications/Docker.app/Contents/Resources/bin",
        r"C:\Program Files\Docker\Docker\resources\bin",
    ]
    .iter()
    .find_map(|d| cs_core::platform::find_program(name, std::ffi::OsStr::new(d)))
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
pub fn mcp_config(cs_bin: &Path) -> serde_json::Value {
    json!({
        "mcpServers": {
            "commonshell": {"type": "stdio", "command": cs_bin, "args": ["mcp"], "alwaysLoad": true},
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
pub fn claude_settings(cs_bin: &Path) -> serde_json::Value {
    claude_settings_with(cs_bin, true)
}

/// [`claude_settings`], with the token settings only when `save_tokens` is on.
pub fn claude_settings_with(cs_bin: &Path, save_tokens: bool) -> serde_json::Value {
    let mut s = claude_settings_base(cs_bin);
    if save_tokens {
        for (k, v) in token_settings() {
            s.as_object_mut().expect("object").entry(k).or_insert(v);
        }
    }
    s
}

fn claude_settings_base(cs_bin: &Path) -> serde_json::Value {
    let cs = quote(cs_bin);
    let hook = |event: &str, timeout: u32| json!([{"hooks": [{"type": "command", "command": format!("{cs} memory hook {event}"), "timeout": timeout}]}]);
    json!({
        "hooks": {
            "SessionStart": hook("session-start", 20),
            "UserPromptSubmit": hook("prompt", 15),
            "SessionEnd": hook("session-end", 10),
            // Research is kept when each turn ends (tabs stay open for days).
            "Stop": hook("stop", 20),
            // Grading answers safe permission prompts in terminal tabs.
            "PermissionRequest": hook("permission", 5),
            // A failed tool call gets the stored lessons about its error at once.
            "PostToolUseFailure": hook("tool-failure", 10),
            // Subagents see no prompt or session start: they get the task's learnings here.
            "SubagentStart": hook("subagent-start", 15),
            // Earlier research is used instead of looking the same thing up again
            // (web search and fetch, curl/wget, web-fetch helper agents).
            "PreToolUse": [{"matcher": "WebSearch|WebFetch|Bash|Agent|Task", "hooks": [{"type": "command",
                "command": format!("{cs} memory hook research"), "timeout": 10}]}],
        },
        "permissions": {
            "allow": [
                "mcp__commonshell__memory_record",
                "mcp__commonshell__memory_search",
                "mcp__commonshell__library_search",
                "mcp__commonshell__library_read",
                "mcp__commonshell__library_list",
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

/// Claude Code settings that cut tokens without changing what the agent can do,
/// for every Claude tab (plain and agent). Measured on this project's own usage
/// (`cs usage`): most cache writes were full rebuilds after a break of 5 to 60
/// minutes, and most requests carried over 200k tokens of context.
///
/// - `promptCacheTtl` 1h: a tab idle for a few minutes reads its cache again
///   instead of writing all of it anew (Bedrock and API keys default to 5m).
/// - `autoCompactWindow` 300k: compact long conversations well before the 1M
///   window; long contexts cost more on every request and are answered worse.
/// - `skillListingBudgetFraction` / `skillListingMaxDescChars`: the skill list
///   sent with every request (8.6k tokens here with 104 skills) is kept short;
///   skills still load in full when used.
/// - `bashOutputMaxChars` 12k: longer command output goes to a file that
///   Claude can read, with a preview, instead of all of it inline.
pub const TOKEN_SETTINGS: &[(&str, &str)] = &[
    ("promptCacheTtl", r#""1h""#),
    ("autoCompactWindow", "300000"),
    ("skillListingBudgetFraction", "0.003"),
    ("skillListingMaxDescChars", "300"),
    ("bashOutputMaxChars", "12000"),
];

/// The person's own Claude Code settings (`~/.claude/settings.json`, or under
/// `CLAUDE_CONFIG_DIR`); empty when there are none.
fn user_claude_settings() -> serde_json::Value {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".claude")));
    dir.and_then(|d| std::fs::read_to_string(d.join("settings.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// [`TOKEN_SETTINGS`] minus whatever the person set themselves (their choice
/// wins; a flag's settings would otherwise override theirs).
pub fn token_settings_for(user: &serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    let user_env = |k: &str| std::env::var_os(k).is_some() || user["env"].get(k).is_some();
    TOKEN_SETTINGS
        .iter()
        .filter(|(k, _)| user.get(*k).is_none())
        .filter(|(k, _)| match *k {
            "promptCacheTtl" => !user_env("CLAUDE_CODE_PROMPT_CACHE_TTL"),
            "bashOutputMaxChars" => !user_env("BASH_MAX_OUTPUT_LENGTH"),
            "autoCompactWindow" => !user_env("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"),
            _ => true,
        })
        .map(|(k, v)| (k.to_string(), serde_json::from_str(v).expect("valid JSON")))
        .collect()
}

pub fn token_settings() -> serde_json::Map<String, serde_json::Value> {
    token_settings_for(&user_claude_settings())
}

/// A settings file with just [`token_settings`], for Claude tabs that aren't
/// agent sessions (those get them in their own settings). `None` when the
/// person has set all of them already.
/// `None` too when `save_tokens` is turned off.
pub fn token_settings_file(cfg: &Config) -> Result<Option<PathBuf>> {
    if !cfg.features.on(Feature::SaveTokens) {
        return Ok(None);
    }
    let t = token_settings();
    if t.is_empty() {
        return Ok(None);
    }
    write_fixed(&cfg.home, "claude-tokens", &serde_json::to_string_pretty(&t)?).map(Some)
}

/// Whether Claude Code would cache for only 5 minutes here without Commonshell:
/// it does on an API key, Bedrock, Vertex or Foundry, and caches for an hour on a
/// Claude subscription. Only then is a cache kept warm across a break Commonshell's doing.
pub fn short_cache_by_default() -> bool {
    short_cache_for(&user_claude_settings(), |k| std::env::var_os(k).is_some())
}

pub fn short_cache_for(user: &serde_json::Value, env: impl Fn(&str) -> bool) -> bool {
    const NOT_SUBSCRIPTION: &[&str] = &[
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
    ];
    let set = |k: &str| env(k) || user["env"].get(k).is_some_and(|v| !matches!(v.as_str(), Some("" | "0" | "false")));
    NOT_SUBSCRIPTION.iter().any(|k| set(k))
        || ["apiKeyHelper", "awsCredentialExport", "awsAuthRefresh"].iter().any(|k| user.get(*k).is_some())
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
pub fn write_fixed(dir: &Path, stem: &str, body: &str) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(body.as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("{stem}-{hash}.json"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body) {
        // On a fresh install the folder isn't there yet.
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".{stem}-{hash}.tmp"));
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

/// Settings for a CSPA worker: `base` (an agent session's, or nothing when
/// learning memory is off) plus the gate, which checks every tool call.
///
/// Claude Code blocks a call only on exit code 2: any other failure lets it
/// through. So whatever goes wrong with `cs gate` becomes a 2, and the gate
/// gives up on its own well before the hook's timeout (which doesn't block).
pub fn worker_settings(cs_bin: &Path, mut base: serde_json::Value) -> serde_json::Value {
    if !base.is_object() {
        base = json!({});
    }
    let gate = json!({"matcher": "*", "hooks": [{"type": "command",
        "command": format!("{} gate || exit 2", quote(cs_bin)), "timeout": 60}]});
    let mut before = vec![gate];
    before.extend(base["hooks"]["PreToolUse"].as_array().cloned().unwrap_or_default());
    base["hooks"]["PreToolUse"] = before.into();
    // A project's own settings can't turn the gate off.
    base["disableAllHooks"] = false.into();
    base
}

/// `claude` arguments for CSPA's workers. Works with learning memory off too:
/// the gate doesn't depend on it.
pub fn worker_args(dir: &Path, cs_bin: &Path, memory: Option<Features>) -> Result<Vec<String>> {
    let base = memory.map(|f| claude_settings_with(cs_bin, f.on(Feature::SaveTokens))).unwrap_or_default();
    let mcp = write_fixed(dir, "claude-mcp", &serde_json::to_string_pretty(&mcp_config(cs_bin))?)?;
    let settings = write_fixed(dir, "claude-worker", &serde_json::to_string_pretty(&worker_settings(cs_bin, base))?)?;
    Ok(vec![
        "--mcp-config".into(),
        mcp.display().to_string(),
        "--settings".into(),
        settings.display().to_string(),
    ])
}

/// Write the session config next to the stack and return the `claude` arguments.
pub fn agent_launch(cfg: &Config, cs_bin: &Path) -> Result<AgentLaunch> {
    install(cfg)?;
    let mcp = write_fixed(&cfg.home, "claude-mcp", &serde_json::to_string_pretty(&mcp_config(cs_bin))?)?;
    let settings = write_fixed(&cfg.home, "claude-settings", &serde_json::to_string_pretty(&claude_settings_with(cs_bin, cfg.features.on(Feature::SaveTokens)))?)?;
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
    fn token_settings_leave_the_persons_own_choices_alone() {
        let all = token_settings_for(&json!({}));
        assert_eq!(all.len(), TOKEN_SETTINGS.len());
        assert_eq!(all["promptCacheTtl"], "1h");
        assert_eq!(all["bashOutputMaxChars"], 12000);
        let mine = token_settings_for(&json!({"promptCacheTtl": "5m", "autoCompactWindow": 900000,
            "env": {"BASH_MAX_OUTPUT_LENGTH": "50000"}}));
        assert!(!mine.contains_key("promptCacheTtl") && !mine.contains_key("autoCompactWindow"));
        assert!(!mine.contains_key("bashOutputMaxChars"), "their env var sizes Bash output");
        assert!(mine.contains_key("skillListingBudgetFraction"));
        let s = claude_settings(Path::new("/bin/cs"));
        assert_eq!(s["promptCacheTtl"], "1h");
        assert!(s["hooks"]["SessionStart"].is_array());
        let off = claude_settings_with(Path::new("/bin/cs"), false);
        assert!(off.get("autoCompactWindow").is_none() && off.get("skillListingBudgetFraction").is_none());

        let none = |_: &str| false;
        assert!(!short_cache_for(&json!({}), none), "a subscription caches for an hour already");
        assert!(short_cache_for(&json!({"awsCredentialExport": "x"}), none));
        assert!(short_cache_for(&json!({"env": {"CLAUDE_CODE_USE_BEDROCK": "1"}}), none));
        assert!(!short_cache_for(&json!({"env": {"CLAUDE_CODE_USE_BEDROCK": "0"}}), none));
        assert!(short_cache_for(&json!({}), |k| k == "ANTHROPIC_API_KEY"));
    }

    #[test]
    fn a_workers_gate_comes_first_and_fails_closed() {
        let cs = Path::new("/A b/cs");
        for base in [json!(null), claude_settings_with(cs, true)] {
            let extra = base["hooks"]["PreToolUse"].as_array().map_or(0, Vec::len);
            let s = worker_settings(cs, base);
            let before = s["hooks"]["PreToolUse"].as_array().unwrap();
            assert_eq!(before.len(), extra + 1);
            assert_eq!(before[0]["matcher"], "*");
            assert_eq!(before[0]["hooks"][0]["command"], "'/A b/cs' gate || exit 2");
            assert_eq!(s["disableAllHooks"], false);
        }
        let dir = tempfile::tempdir().unwrap();
        let args = worker_args(dir.path(), cs, None).unwrap();
        assert!(std::fs::read_to_string(&args[3]).unwrap().contains("gate || exit 2"));
    }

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
    fn agent_sessions_reach_the_graph_only_through_commonshell() {
        let m = mcp_config(Path::new("/bin/cs"));
        let servers = m["mcpServers"].as_object().unwrap();
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["commonshell"]);
        assert_eq!(servers["commonshell"]["alwaysLoad"], true);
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
        let s = claude_settings(Path::new("/Apps/It's here/cs"));
        let cmd = s["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert_eq!(cmd, r"'/Apps/It'\''s here/cs' memory hook session-start");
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
        let a = agent_launch(&cfg, Path::new("/bin/cs")).unwrap();
        let b = agent_launch(&cfg, Path::new("/bin/cs")).unwrap();
        assert_eq!(a.args, b.args, "the same settings, the same file");
        let first = std::fs::read_to_string(&a.args[3]).unwrap();
        // Different hooks (another cs) go to a new file; the old one is left as it was.
        let c = agent_launch(&cfg, Path::new("/other/cs")).unwrap();
        assert_ne!(a.args[3], c.args[3]);
        assert_eq!(std::fs::read_to_string(&a.args[3]).unwrap(), first);
    }
}
