//! Data directory and `config.toml`.

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::APP_NAME;

/// `$COMMONSHELL_HOME`, else `~/.commonshell`.
static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Use `dir` for all data. Mobile apps call this with their sandbox directory
/// before opening anything; it can only be set once.
pub fn set_data_dir(dir: PathBuf) -> Result<()> {
    DATA_DIR.set(dir).map_err(|_| anyhow::anyhow!("data directory is already set"))
}

pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = DATA_DIR.get() {
        return Ok(dir.clone());
    }
    if let Some(dir) = std::env::var_os("COMMONSHELL_HOME") {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::home_dir().context("cannot find home directory")?;
    Ok(home.join(format!(".{APP_NAME}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmMode {
    /// Local model where it has proven reliable, Claude otherwise or on failure.
    Hybrid,
    /// Local model only; never calls the Claude API.
    Local,
    /// Claude only.
    Claude,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub mode: LlmMode,
    pub ollama_host: String,
    pub local_model: String,
    /// Used for planning and other quality-sensitive work.
    pub claude_model: String,
    /// Used for cheap, high-volume work such as reflection.
    pub claude_fast_model: String,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            mode: LlmMode::Hybrid,
            ollama_host: "http://127.0.0.1:11434".into(),
            local_model: "qwen3:30b-a3b".into(),
            claude_model: "claude-sonnet-5-5".into(),
            claude_fast_model: "claude-haiku-5-5".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TestConfig {
    /// Use an already running WebDriver server (Selenium Grid, Appium, safaridriver ...)
    /// instead of starting chromedriver.
    pub webdriver_url: Option<String>,
    pub browser: String,
    /// Session capabilities; replaces the default headless-Chrome ones (e.g. for Appium).
    pub capabilities: Option<serde_json::Value>,
    /// How long element lookups wait before failing.
    pub timeout_secs: u64,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self { webdriver_url: None, browser: "chrome".into(), capabilities: None, timeout_secs: 5 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    /// Shown on other devices; defaults to the host name.
    pub device_name: Option<String>,
    /// Use public relay and address-lookup servers so devices on different
    /// networks can reach each other. They only see encrypted traffic. When
    /// off, devices only connect over addresses they already know (same LAN).
    pub relay: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self { device_name: None, relay: true }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub llm: LlmConfig,
    pub test: TestConfig,
    pub sync: SyncConfig,
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = data_dir()?.join("config.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }
}
