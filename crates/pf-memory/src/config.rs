//! Settings, read from `~/.pathfinder/memory/.env` (or `$PF_MEMORY_ENV`) and
//! overridden by the process environment. The same file is the env file of
//! the Docker Compose stack, so one place configures both.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};

/// Everything the memory layer needs. Secrets (API keys, the member token)
/// are only ever read from here and are never logged.
#[derive(Debug, Clone)]
pub struct Config {
    /// `~/.pathfinder/memory`: ledger, outbox, cached digests, stack files.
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
        let env_file = std::env::var_os("PF_MEMORY_ENV")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".env"));
        let mut vars = read_env_file(&env_file).unwrap_or_default();
        for (k, v) in std::env::vars() {
            vars.insert(k, v);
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
        let user_id = get("PF_USER_ID")
            .or_else(|| get("USER"))
            .map(|u| sanitize_id(&u))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "me".into());
        Self {
            home,
            env_file,
            team_id: get("PF_TEAM_ID")
                .map(|t| sanitize_id(&t))
                .filter(|t| !t.is_empty()),
            user_id,
            worker_url: get("PF_MEMORY_WORKER_URL").map(|u| u.trim_end_matches('/').to_string()),
            member_token: get("PF_MEMORY_TOKEN"),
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
            net_timeout: secs("PF_MEMORY_NET_TIMEOUT_SECS", 8),
            llm_timeout: secs("PF_MEMORY_LLM_TIMEOUT_SECS", 90),
            recall_budget: get("PF_MEMORY_RECALL_BUDGET_MS")
                .and_then(|v| v.parse().ok())
                .map(Duration::from_millis)
                .unwrap_or(Duration::from_millis(3500)),
            snapshot_every_days: get("PF_MEMORY_SNAPSHOT_DAYS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(7),
            resend_after: Duration::from_secs(
                60 * get("PF_MEMORY_RESEND_MINUTES")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(30u64),
            ),
            stack_name: get("PF_MEMORY_STACK")
                .map(|s| sanitize_id(&s))
                .unwrap_or_else(|| "pathfinder-memory".into()),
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

/// `$PATHFINDER_HOME/memory`, or `~/.pathfinder/memory`.
pub fn memory_home() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("PF_MEMORY_HOME") {
        return Ok(PathBuf::from(dir));
    }
    let base = match std::env::var_os("PATHFINDER_HOME") {
        Some(d) => PathBuf::from(d),
        None => std::env::home_dir()
            .context("cannot find home directory")?
            .join(".pathfinder"),
    };
    Ok(base.join("memory"))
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

pub fn parse_env(text: &str) -> HashMap<String, String> {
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
            "# c\nexport PF_TEAM_ID=Acme Corp\nPF_USER_ID='alice'\nLLM_MODEL=\"m\"\nX=1 # note\nbad line\n",
        );
        assert_eq!(vars["PF_TEAM_ID"], "Acme Corp");
        assert_eq!(vars["PF_USER_ID"], "alice");
        assert_eq!(vars["LLM_MODEL"], "m");
        assert_eq!(vars["X"], "1");
        let c = Config::from_vars("/h".into(), "/h/.env".into(), &vars);
        assert_eq!(c.team_id.as_deref(), Some("acme-corp"));
        assert_eq!(c.user_id, "alice");
        assert!(!c.sync_enabled());
        assert_eq!(c.graphiti_url, "http://127.0.0.1:8000/mcp");
        assert_eq!(c.llm.provider, "anthropic");
    }

    #[test]
    fn ids_are_safe_for_object_keys() {
        assert_eq!(sanitize_id(" Bob/../Smith "), "bob----smith");
        assert_eq!(sanitize_id("a.b@c"), "a-b-c");
    }
}
