//! Settings, read from `~/.commonshell/memory/.env` (or `$CS_MEMORY_ENV`) and
//! overridden by the process environment. The same file is the env file of
//! the Docker Compose stack, so one place configures both.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;

use crate::features::Features;

/// Everything the memory layer needs. Secrets (API keys, the member token)
/// are only ever read from here and are never logged.
#[derive(Debug, Clone)]
pub struct Config {
    /// `~/.commonshell/memory`: ledger, outbox, cached digests, stack files.
    pub home: PathBuf,
    pub env_file: PathBuf,
    pub team_id: Option<String>,
    pub user_id: String,
    /// Cloudflare Worker that issues presigned URLs. Sync is off without it.
    pub worker_url: Option<String>,
    /// Bearer token that identifies this member to the Worker.
    pub member_token: Option<String>,
    /// Graphiti MCP endpoint (localhost only).
    pub graphiti_url: String,
    pub llm: LlmConfig,
    /// Timeout for one network request (sync, Worker, Graphiti).
    pub net_timeout: Duration,
    /// Timeout for one LLM request.
    pub llm_timeout: Duration,
    /// How long recall waits for the graph before showing the cached digest.
    pub recall_budget: Duration,
    /// Write a full team snapshot when the newest one is older than this.
    pub snapshot_every_days: i64,
    /// Re-send an episode Graphiti accepted but never stored after this long.
    pub resend_after: Duration,
    /// Docker Compose project name (one stack per machine; override to run two).
    pub stack_name: String,
    /// What agent sessions do (see [`crate::features`]).
    pub features: Features,
    /// How earlier research is used before a web search (`CS_RESEARCH_REUSE`:
    /// offer, skip or off; see [`crate::research`]).
    pub research_reuse: crate::research::ReuseMode,
}

#[derive(Debug, Clone)]
pub struct LlmConfig {
    /// `anthropic`, or any OpenAI-compatible provider (`openai`, `groq`, `gemini`, Ollama via `openai`).
    pub provider: String,
    pub model: String,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}

pub const DEFAULT_GRAPHITI_PORT: u16 = 8000;

impl Config {
    /// Load from the default location.
    pub fn load() -> Result<Self> {
        let home = memory_home()?;
        let env_file = std::env::var_os("CS_MEMORY_ENV")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".env"));
        let mut vars = read_env_file(&env_file).unwrap_or_default();
        for (k, v) in std::env::vars() {
            vars.insert(k, v);
        }
        // Old names in the environment (see `old_env`), unless the new one is set there.
        for (k, v) in cs_core::legacy::old_env() {
            if let Some(v) = v.to_str() {
                vars.insert(k, v.to_string());
            }
        }
        Ok(Self::from_vars(home, env_file, &vars))
    }

    pub fn from_vars(home: PathBuf, env_file: PathBuf, vars: &HashMap<String, String>) -> Self {
        let get = |k: &str| {
            vars.get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let secs = |k: &str, d: u64| {
            get(k)
                .and_then(|v| v.parse().ok())
                .map(Duration::from_secs)
                .unwrap_or(Duration::from_secs(d))
        };
        let port = get("GRAPHITI_MCP_PORT")
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_GRAPHITI_PORT);
        let user_id = get("CS_USER_ID")
            .or_else(|| get("USER"))
            .map(|u| sanitize_id(&u))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "me".into());
        Self {
            home,
            env_file,
            team_id: get("CS_TEAM_ID")
                .map(|t| sanitize_id(&t))
                .filter(|t| !t.is_empty()),
            user_id,
            worker_url: get("CS_MEMORY_WORKER_URL").map(|u| u.trim_end_matches('/').to_string()),
            member_token: get("CS_MEMORY_TOKEN"),
            graphiti_url: get("GRAPHITI_MCP_URL")
                .unwrap_or_else(|| format!("http://127.0.0.1:{port}/mcp")),
            llm: LlmConfig {
                provider: get("LLM_PROVIDER")
                    .unwrap_or_else(|| "anthropic".into())
                    .to_ascii_lowercase(),
                model: get("LLM_MODEL").unwrap_or_else(|| "claude-haiku-5-5".into()),
                api_key: get("LLM_API_KEY"),
                base_url: get("LLM_BASE_URL"),
            },
            net_timeout: secs("CS_MEMORY_NET_TIMEOUT_SECS", 8),
            llm_timeout: secs("CS_MEMORY_LLM_TIMEOUT_SECS", 90),
            recall_budget: get("CS_MEMORY_RECALL_BUDGET_MS")
                .and_then(|v| v.parse().ok())
                .map(Duration::from_millis)
                .unwrap_or(Duration::from_millis(3500)),
            snapshot_every_days: get("CS_MEMORY_SNAPSHOT_DAYS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(7),
            resend_after: Duration::from_secs(
                60 * get("CS_MEMORY_RESEND_MINUTES")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(30u64),
            ),
            stack_name: get("CS_MEMORY_STACK")
                .map(|s| sanitize_id(&s))
                .unwrap_or_else(|| "pathfinder-memory".into()),
            features: Features::from_vars(vars),
            research_reuse: crate::research::ReuseMode::parse(get("CS_RESEARCH_REUSE").as_deref()),
        }
    }

    /// Team sync is configured (it can still fail at runtime and stay queued).
    pub fn sync_enabled(&self) -> bool {
        self.team_id.is_some() && self.worker_url.is_some() && self.member_token.is_some()
    }

    pub fn ledger_path(&self) -> PathBuf {
        self.home.join("ledger.db")
    }

    pub fn outbox_dir(&self) -> PathBuf {
        self.home.join("outbox")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.home.join("cache")
    }

    pub fn log_path(&self) -> PathBuf {
        self.home.join("memory.log")
    }
}

/// `$CS_MEMORY_HOME`, else `memory` in the data folder
/// ([`cs_core::config::data_dir`]: `~/.commonshell/memory`).
pub fn memory_home() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("CS_MEMORY_HOME").or_else(|| std::env::var_os(OLD_MEMORY_HOME)) {
        return Ok(PathBuf::from(dir));
    }
    Ok(cs_core::config::data_dir()?.join("memory"))
}

/// `CS_MEMORY_HOME` before the rename.
const OLD_MEMORY_HOME: &str = "PF_MEMORY_HOME"; // rename:keep

/// Settings the Team screen reads and writes (all live in the `.env` file).
pub const TEAM_KEYS: &[&str] = &[
    "CS_TEAM_ID",
    "CS_USER_ID",
    "CS_MEMORY_WORKER_URL",
    "CS_MEMORY_TOKEN",
    "LLM_PROVIDER",
    "LLM_MODEL",
    "LLM_API_KEY",
    "LLM_BASE_URL",
    "EMBEDDER_PROVIDER",
    "EMBEDDER_MODEL",
    "EMBEDDER_API_KEY",
    "EMBEDDER_BASE_URL",
];

/// Never sent back to the UI: only whether each is set.
pub const SECRET_KEYS: &[&str] = &["CS_MEMORY_TOKEN", "LLM_API_KEY", "EMBEDDER_API_KEY"];

/// The team settings as stored, secrets replaced by whether they are set.
pub fn team_settings(env_file: &Path) -> serde_json::Value {
    let vars = read_env_file(env_file).unwrap_or_default();
    let mut out = serde_json::Map::new();
    for k in TEAM_KEYS {
        let v = vars.get(*k).cloned().unwrap_or_default();
        let value = if SECRET_KEYS.contains(k) {
            serde_json::json!({ "set": !v.trim().is_empty() })
        } else {
            serde_json::Value::String(v)
        };
        out.insert((*k).to_string(), value);
    }
    serde_json::Value::Object(out)
}

/// Set keys in an env file in place: existing lines are replaced, comments,
/// order and every other line are kept, new keys are appended. Only
/// [`TEAM_KEYS`] may be written this way. The file stays owner-only.
pub fn update_env_file(path: &Path, updates: &[(String, String)]) -> Result<()> {
    for (k, _) in updates {
        anyhow::ensure!(
            TEAM_KEYS.contains(&k.as_str()),
            "`{k}` is not a team setting"
        );
    }
    write_env_keys(path, updates)
}

/// [`update_env_file`] for any key (callers check which keys they write).
/// The memory settings the app can change, with the values each accepts.
pub const SETTINGS: &[(&str, &str, &[&str])] = &[
    ("research_reuse", "CS_RESEARCH_REUSE", &["auto", "skip", "offer", "off"]),
    ("summary_model", "CS_SUMMARY_MODEL", &["haiku", "sonnet", "opus"]),
];

/// Save one memory setting (`name` as in [`SETTINGS`]) to the settings file.
pub fn save_setting(path: &Path, name: &str, value: &str) -> Result<()> {
    let Some((_, key, values)) = SETTINGS.iter().find(|(n, _, _)| *n == name) else {
        anyhow::bail!("unknown memory setting `{name}`");
    };
    anyhow::ensure!(values.contains(&value), "`{value}` is not a value for {name} ({})", values.join(", "));
    write_env_keys(path, &[(key.to_string(), value.to_string())])
}

pub(crate) fn write_env_keys(path: &Path, updates: &[(String, String)]) -> Result<()> {
    for (k, v) in updates {
        anyhow::ensure!(!v.contains(['\n', '\r']), "`{k}` must be one line");
    }
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut pending: Vec<&(String, String)> = updates.iter().collect();
    let mut lines: Vec<String> = Vec::new();
    let key_of = |line: &str| -> Option<String> {
        if line.trim_start().starts_with('#') {
            return None;
        }
        let l = line.trim_start();
        l.strip_prefix("export ").unwrap_or(l).split_once('=').map(|(k, _)| k.trim().to_string())
    };
    let present: Vec<String> = text.lines().filter_map(key_of).collect();
    for line in text.lines() {
        let Some(key) = key_of(line) else {
            lines.push(line.to_string());
            continue;
        };
        // A key under its name from before the rename (see `new_env_name`) is
        // written under the new name in its place, or dropped when the file
        // has the new name too.
        let renamed = cs_core::legacy::new_env_name(&key).filter(|n| updates.iter().any(|(k, _)| k == n));
        if let Some(new) = &renamed
            && present.contains(new)
        {
            continue;
        }
        let key = renamed.unwrap_or(key);
        match pending.iter().position(|(pk, _)| *pk == key) {
            Some(i) => {
                let (k, v) = pending.remove(i);
                lines.push(format!("{k}={}", quote_env(v)));
            }
            None => lines.push(line.to_string()),
        }
    }
    for (k, v) in pending {
        lines.push(format!("{k}={}", quote_env(v)));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, lines.join("\n") + "\n")?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn quote_env(v: &str) -> String {
    let v = v.trim();
    if v.is_empty()
        || v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@+,=".contains(c))
    {
        v.to_string()
    } else {
        format!("\"{}\"", v.replace('"', ""))
    }
}

/// IDs end up in object keys and graph names: keep them to `[a-z0-9_-]`.
pub fn sanitize_id(s: &str) -> String {
    s.trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// `KEY=value` lines; `#` comments; optional `export`, single or double quotes.
pub fn read_env_file(path: &Path) -> Result<HashMap<String, String>> {
    let text = std::fs::read_to_string(path)?;
    Ok(parse_env(&text))
}

/// The settings in an env file. A key under its name from before the rename
/// (see [`cs_core::legacy::new_env_name`]) counts under the new name unless
/// the file has that too.
pub fn parse_env(text: &str) -> HashMap<String, String> {
    let mut out = parse_env_as_written(text);
    let old: Vec<(String, String)> = out
        .iter()
        .filter_map(|(k, v)| Some((cs_core::legacy::new_env_name(k)?, v.clone())))
        .collect();
    for (k, v) in old {
        out.entry(k).or_insert(v);
    }
    out
}

fn parse_env_as_written(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        let v = if v.len() >= 2
            && (v.starts_with('"') && v.ends_with('"') || v.starts_with('\'') && v.ends_with('\''))
        {
            &v[1..v.len() - 1]
        } else {
            // Unquoted: drop a trailing ` # comment`.
            v.split(" #").next().unwrap_or(v).trim()
        };
        out.insert(k.trim().to_string(), v.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_files_parse() {
        let vars = parse_env(
            "# c\nexport CS_TEAM_ID=Acme Corp\nCS_USER_ID='alice'\nLLM_MODEL=\"m\"\nX=1 # note\nbad line\n",
        );
        assert_eq!(vars["CS_TEAM_ID"], "Acme Corp");
        assert_eq!(vars["CS_USER_ID"], "alice");
        assert_eq!(vars["LLM_MODEL"], "m");
        assert_eq!(vars["X"], "1");
        let c = Config::from_vars("/h".into(), "/h/.env".into(), &vars);
        assert_eq!(c.team_id.as_deref(), Some("acme-corp"));
        assert_eq!(c.user_id, "alice");
        assert!(!c.sync_enabled());
        assert_eq!(c.graphiti_url, "http://127.0.0.1:8000/mcp");
        assert_eq!(c.llm.provider, "anthropic");
    }

    /// An `.env` written before the rename: its keys count under the new
    /// names, and an update writes the new name in the old one's place.
    #[test]
    fn env_files_from_before_the_rename() {
        let old = "PF_TEAM_ID=acme\nPF_USER_ID=bob\nCS_USER_ID=alice\n"; // rename:keep
        let vars = parse_env(old);
        assert_eq!((vars["CS_TEAM_ID"].as_str(), vars["CS_USER_ID"].as_str()), ("acme", "alice"));
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(".env");
        std::fs::write(&p, old).unwrap();
        write_env_keys(&p, &[("CS_TEAM_ID".into(), "beta".into()), ("CS_USER_ID".into(), "carol".into())]).unwrap();
        // The old user line goes (the new one is there); the team line is renamed.
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "CS_TEAM_ID=beta\nCS_USER_ID=carol\n");
    }

    #[test]
    fn env_files_are_updated_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(".env");
        std::fs::write(
            &p,
            "# who\nCS_TEAM_ID=old\n# CS_USER_ID=commented\nOTHER=keep # note\n",
        )
        .unwrap();
        update_env_file(
            &p,
            &[
                ("CS_TEAM_ID".into(), "acme".into()),
                ("CS_USER_ID".into(), "alice".into()),
                ("LLM_API_KEY".into(), "sk-abc 123".into()),
            ],
        )
        .unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(
            text,
            "# who\nCS_TEAM_ID=acme\n# CS_USER_ID=commented\nOTHER=keep # note\nCS_USER_ID=alice\nLLM_API_KEY=\"sk-abc 123\"\n"
        );
        assert_eq!(parse_env(&text)["LLM_API_KEY"], "sk-abc 123");
        let shown = team_settings(&p);
        assert_eq!(shown["CS_TEAM_ID"], "acme");
        assert_eq!(shown["LLM_API_KEY"], serde_json::json!({"set": true}));
        assert_eq!(shown["CS_MEMORY_TOKEN"], serde_json::json!({"set": false}));
        assert!(update_env_file(&p, &[("PATH".into(), "x".into())]).is_err());
        assert!(update_env_file(&p, &[("CS_TEAM_ID".into(), "a\nb".into())]).is_err());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn ids_are_safe_for_object_keys() {
        assert_eq!(sanitize_id(" Bob/../Smith "), "bob----smith");
        assert_eq!(sanitize_id("a.b@c"), "a-b-c");
    }

    #[test]
    fn memory_settings_save_only_known_names_and_values() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join(".env");
        save_setting(&env, "research_reuse", "skip").unwrap();
        save_setting(&env, "summary_model", "sonnet").unwrap();
        let text = std::fs::read_to_string(&env).unwrap();
        assert!(text.contains("CS_RESEARCH_REUSE=skip") && text.contains("CS_SUMMARY_MODEL=sonnet"), "{text}");
        assert!(save_setting(&env, "research_reuse", "always").is_err());
        assert!(save_setting(&env, "api_key", "x").is_err());
        assert!(save_setting(&env, "summary_model", "gpt").is_err());
    }
}
