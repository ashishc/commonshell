//! Tasks from a paired AI agent (`cs_remote::AgentServer`): the rules for tabs
//! nobody at this Mac opened. Each runs in its own folder under `agents/work/`
//! in the data folder, and that folder is how a tab is known to be one.
//!
//! Such a tab, whatever the other settings say:
//! - always asks before a tool use Claude wants approved. The global mode
//!   (Yolo included), Claude's "Allow everything" setting and what was learned
//!   from earlier approvals don't apply to it;
//! - is always a chat: its questions and its result come through the chat log;
//! - runs on the billing chosen in [`AgentTasks`]: an API key by default.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::{Settings, grade};

/// What a Claude launched for an agent's task is billed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    /// The Anthropic API key in the OS keychain (or `ANTHROPIC_API_KEY`).
    /// Without one, tasks are refused: they never fall back to the login.
    #[default]
    ApiKey,
    /// Whatever the person's own Claude Code is signed in with, such as a Pro
    /// or Max plan. Never the default: the person picks it in Settings.
    ClaudeLogin,
}

/// Settings → Permissions → Tasks from AI agents. A paired phone can't change these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentTasks {
    /// The person has said they run every agent they pair themselves. Until
    /// then no agent can pair and no task is taken.
    pub own_agents: bool,
    pub billing: Billing,
    /// Tasks one agent may start in any 24 hours.
    pub daily_cap: u32,
    /// Tasks of one agent that may be unfinished at the same time.
    pub concurrent: u32,
}

impl AgentTasks {
    pub const MAX_DAILY: u32 = 200;
    pub const MAX_CONCURRENT: u32 = 10;

    /// The limits in force: a hand-edited file can't lift them altogether.
    pub fn limits(&self) -> (u32, u32) {
        (self.daily_cap.min(Self::MAX_DAILY), self.concurrent.min(Self::MAX_CONCURRENT))
    }
}

impl Default for AgentTasks {
    fn default() -> Self {
        Self { own_agents: false, billing: Billing::default(), daily_cap: 20, concurrent: 2 }
    }
}

/// Reads the person's Anthropic API key (set by the app).
pub type KeyFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// The folder agents' tasks run under, given the app's data folder.
pub fn work_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("agents").join("work")
}

/// `settings` as a task's tab uses them: it always asks.
pub(crate) fn always_ask(settings: &mut Settings) {
    // Passed explicitly, so Claude's own `defaultMode` setting doesn't apply either.
    settings.permission_mode = Some("default".into());
    settings.permissions = grade::Mode::Shadow;
}

/// Environment for a task's Claude. `-p` uses `ANTHROPIC_API_KEY` when it is
/// set, ahead of a plan login.
pub(crate) fn launch_env(billing: Billing, key: Option<&KeyFn>) -> Result<Vec<(&'static str, String)>> {
    // Claude keeps its credentials out of the commands, hooks and MCP servers
    // it starts, so a task can't print the key into its result.
    let mut env = vec![("CLAUDE_CODE_SUBPROCESS_ENV_SCRUB", "1".to_string())];
    if billing == Billing::ApiKey {
        match key.and_then(|k| k()).filter(|k| !k.trim().is_empty()) {
            Some(k) => env.push(("ANTHROPIC_API_KEY", k)),
            None => bail!(NO_KEY),
        }
    }
    Ok(env)
}

pub const NO_KEY: &str = "tasks from AI agents run on an Anthropic API key, and this Mac has none. Its owner can add one with `cs auth set-key`, or choose their Claude login in Settings → Permissions → Tasks from AI agents";
