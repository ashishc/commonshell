//! Tasks from a paired AI agent (`cs_remote::AgentServer`): the rules for tabs
//! nobody at this Mac opened. Each runs in its own folder under `agents/work/`
//! in the data folder, and that folder is how a tab is known to be one.
//!
//! Such a tab:
//! - asks once, when it is taken (the person has said they run every agent
//!   they pair), then works without asking for each command. What affects
//!   other people or can't be undone (G4–G5: pushes, publishing, deploys,
//!   spending, destructive commands, credentials) still asks — unless the Mac
//!   is in Yolo ("Allow everything"), in which case nothing asks;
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

/// `settings` as a task's tab uses them.
///
/// In Yolo (`Allow everything`), nothing asks: Claude and Antigravity launch
/// with `--dangerously-skip-permissions`. Otherwise, Claude raises its
/// permission requests and [`grade::Mode::Task`] answers them without asking
/// for ordinary work (G0–G3), while still asking for destructive, irreversible,
/// spending or shared-state steps (G4–G5).
pub(crate) fn task_permissions(settings: &mut Settings) {
    if settings.permissions == grade::Mode::Yolo {
        return;
    }
    // Passed explicitly, so Claude's own `defaultMode` setting doesn't skip
    // the G4–G5 requests the grader must see.
    settings.permission_mode = Some("default".into());
    settings.permissions = grade::Mode::Task;
}

/// Environment for a task's Claude. `-p` uses `ANTHROPIC_API_KEY` when it is
/// set, ahead of a plan login.
pub(crate) fn launch_env(
    billing: Billing,
    key: Option<&KeyFn>,
    yolo: bool,
) -> Result<Vec<(&'static str, String)>> {
    // Claude keeps its credentials out of the commands, hooks and MCP servers
    // it starts, so a task can't print the key into its result. Not in Yolo:
    // when set, Claude ignores `--dangerously-skip-permissions` and asks.
    let scrub = if yolo { "0" } else { "1" };
    let mut env = vec![(crate::spawn::ENV_SCRUB, scrub.to_string())];
    if billing == Billing::ApiKey {
        match key.and_then(|k| k()).filter(|k| !k.trim().is_empty()) {
            Some(k) => env.push(("ANTHROPIC_API_KEY", k)),
            None => bail!(NO_KEY),
        }
    }
    Ok(env)
}

pub const NO_KEY: &str = "tasks from AI agents run on an Anthropic API key, and this Mac has none. Its owner can add one with `cs auth set-key`, or choose their Claude login in Settings → Permissions → Tasks from AI agents";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_permissions_respects_yolo_and_grades_otherwise() {
        let mut yolo = Settings {
            permissions: grade::Mode::Yolo,
            permission_mode: Some("default".into()),
            ..Settings::default()
        };
        task_permissions(&mut yolo);
        assert_eq!(yolo.permissions, grade::Mode::Yolo);

        for mode in [grade::Mode::Shadow, grade::Mode::Careful, grade::Mode::Balanced, grade::Mode::Autonomous] {
            let mut s = Settings {
                permissions: mode,
                permission_mode: Some("bypassPermissions".into()),
                ..Settings::default()
            };
            task_permissions(&mut s);
            assert_eq!(s.permissions, grade::Mode::Task, "{mode:?}");
            assert_eq!(s.permission_mode.as_deref(), Some("default"), "{mode:?}");
        }
    }

    #[test]
    fn launch_env_disables_env_scrub_only_in_yolo() {
        let key: KeyFn = Arc::new(|| Some("k".into()));
        let non_yolo = launch_env(Billing::ApiKey, Some(&key), false).unwrap();
        assert!(non_yolo.contains(&(crate::spawn::ENV_SCRUB, "1".into())));
        assert!(non_yolo.contains(&("ANTHROPIC_API_KEY", "k".into())));

        let yolo = launch_env(Billing::ClaudeLogin, None, true).unwrap();
        assert!(yolo.contains(&(crate::spawn::ENV_SCRUB, "0".into())));
        assert!(!yolo.iter().any(|(k, _)| *k == "ANTHROPIC_API_KEY"));
    }
}
