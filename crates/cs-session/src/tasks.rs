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

use crate::chat::ClaudeQuota;
use crate::{Settings, engines, grade};

/// How Commonshell distributes `auto` tasks between Claude and Antigravity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingStrategy {
    /// Start `auto` tasks on Claude and fall back to Antigravity only after
    /// Claude hits a usage limit. Default on fresh installs so existing setups
    /// do not change unexpectedly.
    #[default]
    FallbackOnly,
    /// Proactive work distribution: honour active Claude cooldowns, switch to
    /// Antigravity before Claude hits its 5-hour or 7-day quota thresholds,
    /// route routine/high-volume/long-running tasks to Antigravity, keep
    /// Claude for work that needs its strengths, and split parallel tasks
    /// across both agents. Reactive fallback on Claude limits remains active.
    Balanced,
    /// Route all `auto` tasks to Antigravity unless the task matches
    /// `claude_patterns` (and Claude is under thresholds/concurrency) or
    /// explicitly requests `agent: "claude"`.
    AntigravityFirst,
}

/// Rules for distributing paired AI agents' `auto` tasks between Claude and
/// Antigravity (`Settings → Permissions → Tasks from AI agents`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentRouting {
    pub strategy: RoutingStrategy,
    /// Switch `auto` tasks proactively to Antigravity when Claude's 5-hour
    /// session usage reaches this percentage (1..=100; default 75%).
    pub claude_session_threshold: u8,
    /// Switch `auto` tasks proactively to Antigravity when Claude's 7-day
    /// weekly usage reaches this percentage (1..=100; default 80%).
    pub claude_weekly_threshold: u8,
    /// Maximum concurrent active `auto` tasks on Claude before parallel tasks
    /// overflow to Antigravity (default 1 on Pro plans).
    pub max_claude_concurrent: u32,
    /// When true, split parallel `auto` bursts across Claude and Antigravity
    /// whenever Claude already has more active tasks than Antigravity.
    pub split_parallel: bool,
    /// Seconds to cache `claude -p "/usage"` probe results (default 120s).
    pub quota_cache_secs: u64,
    /// Case-insensitive substrings (matched against task title/prompt) for
    /// routine, high-volume, or long-running work routed to Antigravity.
    pub antigravity_patterns: Vec<String>,
    /// Case-insensitive substrings for work that benefits from Claude's
    /// strengths (audit, architecture, complex debugging, pricing/spec canon).
    pub claude_patterns: Vec<String>,
}

impl AgentRouting {
    pub const DEFAULT_SESSION_THRESHOLD: u8 = 75;
    pub const DEFAULT_WEEKLY_THRESHOLD: u8 = 80;

    pub fn default_antigravity_patterns() -> Vec<String> {
        [
            "antigravity only",
            "todo-list-check",
            "sync ",
            "e2e",
            "100+",
            "test set",
            "appium",
            "recalibration",
            "re-verify",
            "commit and push",
            "commit+push",
            "tarball",
            "host ",
            "sweep",
            "bulk",
            "benchmark",
            "task ownership",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    }

    pub fn default_claude_patterns() -> Vec<String> {
        [
            "architecture",
            "security",
            "legal audit",
            "audit",
            "root cause",
            "design",
            "spec",
            "pricing canon",
            "code review",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    }

    /// Clamped thresholds (1..=100) and concurrency (>= 1).
    pub fn effective_thresholds(&self) -> (u8, u8, u32) {
        (
            self.claude_session_threshold.clamp(1, 100),
            self.claude_weekly_threshold.clamp(1, 100),
            self.max_claude_concurrent.max(1),
        )
    }
}

impl Default for AgentRouting {
    fn default() -> Self {
        Self {
            strategy: RoutingStrategy::default(),
            claude_session_threshold: Self::DEFAULT_SESSION_THRESHOLD,
            claude_weekly_threshold: Self::DEFAULT_WEEKLY_THRESHOLD,
            max_claude_concurrent: 1,
            split_parallel: true,
            quota_cache_secs: 120,
            antigravity_patterns: Self::default_antigravity_patterns(),
            claude_patterns: Self::default_claude_patterns(),
        }
    }
}

/// Why the router picked an agent for a submitted task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteReason {
    /// Caller explicitly passed `agent: "claude"` or `agent: "antigravity"`.
    Explicit,
    /// `strategy == FallbackOnly`: always start on Claude.
    FallbackOnly,
    /// Claude recently hit a usage limit whose `resets_at` has not passed yet.
    ClaudeCooldown,
    /// Claude's 5-hour session usage is at or above `claude_session_threshold`.
    ProactiveSessionQuota,
    /// Claude's 7-day weekly usage is at or above `claude_weekly_threshold`.
    ProactiveWeeklyQuota,
    /// Task matched a routine / high-volume / long-running Antigravity pattern.
    WorkloadRoutineOrHeavy,
    /// Task matched a Claude-strength pattern (audit, architecture, design, …).
    WorkloadClaudeStrength,
    /// Claude already has active task(s), so this parallel task splits to Antigravity.
    ParallelSplit,
    /// `strategy == AntigravityFirst` default.
    AntigravityFirst,
    /// Default fallback to Claude when below thresholds and under concurrency cap.
    DefaultClaude,
}

/// Deterministic output of [`decide_route`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteDecision {
    /// Chosen engine id (`"claude"` or `"antigravity"`).
    pub agent: String,
    pub reason: RouteReason,
    pub detail: String,
}

/// All inputs to [`decide_route`], kept pure for deterministic unit testing.
#[derive(Debug, Clone, Default)]
pub struct RouteInput<'a> {
    /// Caller's explicit `agent` arg (`None` for omitted / `"auto"`).
    pub requested_agent: Option<&'a str>,
    pub title: &'a str,
    pub prompt: &'a str,
    /// Current Unix timestamp (seconds).
    pub now_unix: i64,
    /// Active Claude cooldown reset timestamp (Unix seconds), if any.
    pub claude_cooldown_until: Option<i64>,
    /// Latest Claude subscription quota snapshot, if available.
    pub quota: Option<&'a ClaudeQuota>,
    /// Currently active (Starting / Busy / Waiting) agent tasks on Claude.
    pub active_claude: usize,
    /// Currently active (Starting / Busy / Waiting) agent tasks on Antigravity.
    pub active_antigravity: usize,
}

const ANTIGRAVITY: &str = "antigravity";

/// Pure, explicit, deterministic work-distribution rule between Claude and Antigravity.
pub fn decide_route(input: &RouteInput<'_>, policy: &AgentRouting) -> RouteDecision {
    // Rule 0: Explicit caller override always wins.
    if let Some(explicit) = input.requested_agent {
        return RouteDecision {
            agent: explicit.to_string(),
            reason: RouteReason::Explicit,
            detail: format!("caller explicitly requested agent `{explicit}`"),
        };
    }

    if policy.strategy == RoutingStrategy::FallbackOnly {
        return RouteDecision {
            agent: engines::CLAUDE.to_string(),
            reason: RouteReason::FallbackOnly,
            detail: "routing strategy is fallback_only; starting on Claude with reactive Antigravity fallback".into(),
        };
    }

    // Rule 1: Active Claude cooldown (0-waste short-circuit after a limit hit).
    if let Some(until) = input.claude_cooldown_until
        && until > input.now_unix
    {
        let mins = ((until - input.now_unix) + 59) / 60;
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::ClaudeCooldown,
            detail: format!("Claude usage limit cooldown active (~{mins}m until reset at {until})"),
        };
    }

    let (session_thresh, weekly_thresh, max_claude) = policy.effective_thresholds();

    // Rule 2: Proactive quota thresholds (switch BEFORE Claude hits 100%).
    if let Some(q) = input.quota {
        if let Some(pct) = q.session_used_pct
            && pct >= session_thresh
        {
            return RouteDecision {
                agent: ANTIGRAVITY.to_string(),
                reason: RouteReason::ProactiveSessionQuota,
                detail: format!("Claude 5h session usage {pct}% >= {session_thresh}% threshold"),
            };
        }
        if let Some(pct) = q.weekly_used_pct
            && pct >= weekly_thresh
        {
            return RouteDecision {
                agent: ANTIGRAVITY.to_string(),
                reason: RouteReason::ProactiveWeeklyQuota,
                detail: format!("Claude 7d weekly usage {pct}% >= {weekly_thresh}% threshold"),
            };
        }
    }

    // Rule 3: Workload classification (routine / high-volume / long-running vs Claude strengths).
    let title_lower = input.title.to_ascii_lowercase();
    let prompt_lower = input.prompt.to_ascii_lowercase();
    let find_match = |patterns: &[String], hay: &str| -> Option<String> {
        patterns
            .iter()
            .filter(|p| !p.trim().is_empty())
            .find(|p| hay.contains(&p.to_ascii_lowercase()))
            .cloned()
    };

    // Hard Antigravity directive in title/prompt overrides Claude patterns.
    if title_lower.contains("antigravity only") || prompt_lower.contains("antigravity only") {
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::WorkloadRoutineOrHeavy,
            detail: "task explicitly specifies Antigravity only".into(),
        };
    }

    let agy_title = find_match(&policy.antigravity_patterns, &title_lower);
    let claude_title = find_match(&policy.claude_patterns, &title_lower);
    let agy_prompt = find_match(&policy.antigravity_patterns, &prompt_lower);
    let claude_prompt = find_match(&policy.claude_patterns, &prompt_lower);

    // Title matches take precedence over prompt matches; routine/heavy in title routes to Antigravity.
    if let Some(pat) = agy_title {
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::WorkloadRoutineOrHeavy,
            detail: format!("task title matched Antigravity workload pattern `{pat}`"),
        };
    }
    if claude_title.is_none()
        && let Some(pat) = agy_prompt
    {
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::WorkloadRoutineOrHeavy,
            detail: format!("task prompt matched Antigravity workload pattern `{pat}`"),
        };
    }

    let claude_match = claude_title.or(claude_prompt);

    // Rule 4: Parallel task splitting across both agents.
    if input.active_claude >= max_claude as usize {
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::ParallelSplit,
            detail: format!(
                "Claude already has {} active task(s) (cap {max_claude}); splitting parallel work to Antigravity",
                input.active_claude
            ),
        };
    }
    if policy.split_parallel && input.active_claude > input.active_antigravity {
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::ParallelSplit,
            detail: format!(
                "balancing parallel tasks (active Claude={}, Antigravity={})",
                input.active_claude, input.active_antigravity
            ),
        };
    }

    // Rule 5: Final selection by strategy and Claude-strength match.
    if let Some(pat) = claude_match {
        return RouteDecision {
            agent: engines::CLAUDE.to_string(),
            reason: RouteReason::WorkloadClaudeStrength,
            detail: format!("task matched Claude-strength pattern `{pat}` with quota headroom available"),
        };
    }

    if policy.strategy == RoutingStrategy::AntigravityFirst {
        return RouteDecision {
            agent: ANTIGRAVITY.to_string(),
            reason: RouteReason::AntigravityFirst,
            detail: "routing strategy is antigravity_first and no Claude-strength pattern matched".into(),
        };
    }

    RouteDecision {
        agent: engines::CLAUDE.to_string(),
        reason: RouteReason::DefaultClaude,
        detail: "Claude has quota headroom and free concurrency slot".into(),
    }
}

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
    /// Whether [`daily_cap`](Self::daily_cap) is enforced. Off by default, and
    /// for settings saved before this switch existed: no daily cap.
    pub daily_cap_on: bool,
    /// Tasks one agent may start in any 24 hours, when `daily_cap_on`. Kept
    /// while the cap is off, so turning it back on restores the number.
    pub daily_cap: u32,
    /// Tasks of one agent that may be unfinished at the same time.
    pub concurrent: u32,
    /// Work-distribution rules between Claude and Antigravity.
    #[serde(default)]
    pub routing: AgentRouting,
}

impl AgentTasks {
    pub const MAX_DAILY: u32 = 200;
    pub const MAX_CONCURRENT: u32 = 10;

    /// The limits in force: the daily cap (`None` when the person turned it
    /// off) and the tasks allowed at once. When on, a hand-edited file can't
    /// lift either past its maximum.
    pub fn limits(&self) -> (Option<u32>, u32) {
        let daily = self.daily_cap_on.then(|| self.daily_cap.min(Self::MAX_DAILY));
        (daily, self.concurrent.min(Self::MAX_CONCURRENT))
    }
}

impl Default for AgentTasks {
    fn default() -> Self {
        Self {
            own_agents: false,
            billing: Billing::default(),
            daily_cap_on: false,
            daily_cap: 20,
            concurrent: 2,
            routing: AgentRouting::default(),
        }
    }
}

/// Reads the person's Anthropic API key (set by the app).
pub type KeyFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// The folder agents' tasks run under, given the app's data folder.
pub fn work_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("agents").join("work")
}

/// Where the marks for careful tasks are kept: `agents/careful/<task folder>`.
/// It sits in the data folder, outside every task's folder, so the task's own
/// agent can't remove its mark (writes to the data folder are hard-denied).
fn careful_dir(work: &Path) -> Option<PathBuf> {
    Some(work.parent()?.join("careful"))
}

/// The task folder (`agents/work/<name>`) that `cwd` is in, if any.
fn task_folder_name(work: &Path, cwd: &Path) -> Option<String> {
    let rest = cwd.strip_prefix(work).ok()?;
    match rest.components().next()? {
        std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// Marks the task in `folder` (`agents/work/<name>`) as careful *before* its
/// tab starts: every request in it, ordinary work included, asks the person,
/// even in Yolo ([`grade::Mode::Approve`]). For an agent's `exec {command}`, which runs only once the
/// person approves it (MUSE-CONTROL-API-DESIGN.md §3.4).
pub fn mark_careful(folder: &Path) -> Result<()> {
    let work = folder.parent().ok_or_else(|| anyhow::anyhow!("not a task folder"))?;
    let name = task_folder_name(work, folder).ok_or_else(|| anyhow::anyhow!("not a task folder"))?;
    let dir = careful_dir(work).ok_or_else(|| anyhow::anyhow!("not a task folder"))?;
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(name), b"")?;
    Ok(())
}

/// Whether `cwd` is in a task marked with [`mark_careful`]. `state_dir` is the
/// app's data folder.
pub fn is_careful(state_dir: &Path, cwd: &Path) -> bool {
    let work = work_dir(state_dir);
    let (Some(name), Some(dir)) = (task_folder_name(&work, cwd), careful_dir(&work)) else {
        return false;
    };
    dir.join(name).is_file()
}

/// `settings` for a careful task's tab: every request asks, and Yolo's
/// `--dangerously-skip-permissions` is never passed.
pub(crate) fn careful_permissions(settings: &mut Settings) {
    settings.permission_mode = Some("default".into());
    settings.permissions = grade::Mode::Approve;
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
    fn the_daily_cap_is_off_by_default_and_a_choice() {
        let d = AgentTasks::default();
        assert!(!d.daily_cap_on);
        assert_eq!(d.daily_cap, 20, "the number offered when it is turned on");
        assert_eq!(d.limits(), (None, 2), "no daily cap; 2 at once is unchanged");

        let on = AgentTasks { daily_cap_on: true, ..d.clone() };
        assert_eq!(on.limits(), (Some(20), 2));
        let huge = AgentTasks { daily_cap_on: true, daily_cap: 5000, concurrent: 99, ..d.clone() };
        assert_eq!(huge.limits(), (Some(AgentTasks::MAX_DAILY), AgentTasks::MAX_CONCURRENT));
        // Off ignores the stored number, however large.
        let off = AgentTasks { daily_cap: 5000, ..d };
        assert_eq!(off.limits().0, None);
    }

    #[test]
    fn the_daily_cap_choice_survives_a_save_and_reload() {
        for on in [true, false] {
            let saved = AgentTasks { own_agents: true, daily_cap_on: on, daily_cap: 7, ..AgentTasks::default() };
            let back: AgentTasks = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            assert_eq!(back, saved);
        }
        // Saved before the switch existed: the number is kept, the cap is off.
        let old: AgentTasks =
            serde_json::from_str(r#"{"own_agents":true,"billing":"claude_login","daily_cap":200,"concurrent":3}"#).unwrap();
        assert!(!old.daily_cap_on);
        assert_eq!((old.daily_cap, old.concurrent, old.billing), (200, 3, Billing::ClaudeLogin));
        assert_eq!(old.limits(), (None, 3));
    }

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
    fn careful_marks_cover_the_task_folder_only() {
        let state = tempfile::tempdir().unwrap();
        let work = work_dir(state.path());
        let a = work.join("aaa");
        let b = work.join("bbb");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        assert!(!is_careful(state.path(), &a));
        mark_careful(&a).unwrap();
        assert!(is_careful(state.path(), &a));
        // Claude may cd deeper; still the same task.
        assert!(is_careful(state.path(), &a.join("sub/dir")));
        // Other tasks, the work folder itself and folders elsewhere are not.
        assert!(!is_careful(state.path(), &b));
        assert!(!is_careful(state.path(), &work));
        assert!(!is_careful(state.path(), state.path()));
        assert!(!is_careful(state.path(), Path::new("/tmp")));
        // The mark is outside the task's folder, where its agent can't reach.
        assert!(!std::fs::read_dir(&a).unwrap().any(|_| true));
        // A careful task never launches in Yolo, and grades in Careful.
        let mut s = Settings { permissions: grade::Mode::Yolo, ..Settings::default() };
        careful_permissions(&mut s);
        assert_eq!(s.permissions, grade::Mode::Approve);
        assert_eq!(s.permission_mode.as_deref(), Some("default"));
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

    fn balanced() -> AgentRouting {
        AgentRouting {
            strategy: RoutingStrategy::Balanced,
            ..Default::default()
        }
    }

    fn quota(session: Option<u8>, weekly: Option<u8>) -> ClaudeQuota {
        ClaudeQuota {
            session_used_pct: session,
            session_resets: None,
            weekly_used_pct: weekly,
            weekly_resets: None,
        }
    }

    #[test]
    fn explicit_agent_always_overrides_rules() {
        let policy = balanced();
        let q = quota(Some(100), Some(95));
        let input = RouteInput {
            requested_agent: Some("claude"),
            title: "todo-list-check: sync Ashish Todo List",
            prompt: "Run E2E sweep",
            now_unix: 1_000,
            claude_cooldown_until: Some(2_000),
            quota: Some(&q),
            active_claude: 3,
            active_antigravity: 0,
        };
        let d = decide_route(&input, &policy);
        assert_eq!(d.agent, "claude");
        assert_eq!(d.reason, RouteReason::Explicit);

        let agy = decide_route(&RouteInput { requested_agent: Some("antigravity"), ..input }, &policy);
        assert_eq!(agy.agent, "antigravity");
        assert_eq!(agy.reason, RouteReason::Explicit);
    }

    #[test]
    fn fallback_only_always_starts_on_claude() {
        let policy = AgentRouting::default();
        assert_eq!(policy.strategy, RoutingStrategy::FallbackOnly);
        let q = quota(Some(95), Some(95));
        let d = decide_route(
            &RouteInput {
                title: "todo-list-check: sync",
                prompt: "100+ page E2E",
                now_unix: 1_000,
                claude_cooldown_until: Some(2_000),
                quota: Some(&q),
                active_claude: 2,
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(d.agent, "claude");
        assert_eq!(d.reason, RouteReason::FallbackOnly);
    }

    #[test]
    fn cooldown_short_circuits_until_reset_time_passes() {
        let policy = balanced();
        let active = decide_route(
            &RouteInput {
                title: "OpenAloud - legal audit",
                now_unix: 1_796_490_000,
                claude_cooldown_until: Some(1_796_493_000),
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(active.agent, "antigravity");
        assert_eq!(active.reason, RouteReason::ClaudeCooldown);

        let expired = decide_route(
            &RouteInput {
                title: "OpenAloud - legal audit",
                now_unix: 1_796_493_000,
                claude_cooldown_until: Some(1_796_493_000),
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(expired.agent, "claude");
        assert_eq!(expired.reason, RouteReason::WorkloadClaudeStrength);
    }

    #[test]
    fn proactive_quota_switches_before_hitting_limit() {
        let policy = balanced();
        // Below thresholds (74% session, 79% weekly): stays on Claude.
        let ok_q = quota(Some(74), Some(79));
        let d = decide_route(
            &RouteInput {
                title: "OpenAloud - legal audit",
                quota: Some(&ok_q),
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(d.agent, "claude");
        assert_eq!(d.reason, RouteReason::WorkloadClaudeStrength);

        // At 5-hour session threshold (75%): switches proactively to Antigravity.
        let sess_q = quota(Some(75), Some(50));
        let d = decide_route(
            &RouteInput {
                title: "OpenAloud - legal audit",
                quota: Some(&sess_q),
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(d.agent, "antigravity");
        assert_eq!(d.reason, RouteReason::ProactiveSessionQuota);

        // At 7-day weekly threshold (80%): switches proactively to Antigravity.
        let week_q = quota(Some(20), Some(80));
        let d = decide_route(
            &RouteInput {
                title: "OpenAloud - architecture design",
                quota: Some(&week_q),
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(d.agent, "antigravity");
        assert_eq!(d.reason, RouteReason::ProactiveWeeklyQuota);
    }

    #[test]
    fn classifies_routine_heavy_vs_claude_strength_workloads() {
        let policy = balanced();
        let low_q = quota(Some(25), Some(40));

        for (title, prompt) in [
            ("todo-list-check: sync Ashish Todo List", "sync todos"),
            ("OpenAloud - 100+ page scan-cleanup test set, all edge cases, full E2E", "run test set"),
            ("OpenAloud scan cleanup: apply recalibration fixes + re-verify real pages", "verify"),
            ("OpenAloud scan-cleanup: commit and push", "commit and push changes"),
            ("Host cs-muse 0.1.5 tarball temporarily for Muse VM", "host tarball"),
            ("Build complete Commonshell task ownership for Muse (Antigravity only)", "build architecture"),
        ] {
            let d = decide_route(
                &RouteInput { title, prompt, quota: Some(&low_q), ..Default::default() },
                &policy,
            );
            assert_eq!(d.agent, "antigravity", "expected antigravity for `{title}`: {d:?}");
            assert_eq!(d.reason, RouteReason::WorkloadRoutineOrHeavy);
        }

        for title in [
            "OpenAloud - press-release and legal audit, what should change in the app",
            "OpenAloud - make yearly $19.99 + lifetime $39.99 the pricing canon everywhere",
            "Commonshell - security review of P2P pairing",
        ] {
            let d = decide_route(
                &RouteInput { title, quota: Some(&low_q), ..Default::default() },
                &policy,
            );
            assert_eq!(d.agent, "claude", "expected claude for `{title}`: {d:?}");
            assert_eq!(d.reason, RouteReason::WorkloadClaudeStrength);
        }
    }

    #[test]
    fn splits_parallel_tasks_across_both_agents() {
        let policy = balanced();
        let low_q = quota(Some(20), Some(30));

        // First task goes to Claude.
        let first = decide_route(
            &RouteInput {
                title: "OpenAloud - legal audit",
                quota: Some(&low_q),
                active_claude: 0,
                active_antigravity: 0,
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(first.agent, "claude");

        // Concurrent second task splits to Antigravity because max_claude_concurrent == 1.
        let second = decide_route(
            &RouteInput {
                title: "OpenAloud - pricing canon update",
                quota: Some(&low_q),
                active_claude: 1,
                active_antigravity: 0,
                ..Default::default()
            },
            &policy,
        );
        assert_eq!(second.agent, "antigravity");
        assert_eq!(second.reason, RouteReason::ParallelSplit);

        // With max_claude_concurrent == 2 and split_parallel == true:
        // Claude=1, Agy=0 -> splits to Antigravity; Claude=1, Agy=1 -> next goes to Claude.
        let mut p2 = balanced();
        p2.max_claude_concurrent = 2;
        let split = decide_route(
            &RouteInput {
                title: "Feature A",
                quota: Some(&low_q),
                active_claude: 1,
                active_antigravity: 0,
                ..Default::default()
            },
            &p2,
        );
        assert_eq!(split.agent, "antigravity");
        assert_eq!(split.reason, RouteReason::ParallelSplit);

        let even = decide_route(
            &RouteInput {
                title: "Feature B",
                quota: Some(&low_q),
                active_claude: 1,
                active_antigravity: 1,
                ..Default::default()
            },
            &p2,
        );
        assert_eq!(even.agent, "claude");
        assert_eq!(even.reason, RouteReason::DefaultClaude);
    }

    #[test]
    fn antigravity_first_keeps_only_claude_strength_on_claude() {
        let policy = AgentRouting {
            strategy: RoutingStrategy::AntigravityFirst,
            ..Default::default()
        };
        let generic = decide_route(&RouteInput { title: "Update docs", ..Default::default() }, &policy);
        assert_eq!(generic.agent, "antigravity");
        assert_eq!(generic.reason, RouteReason::AntigravityFirst);

        let audit = decide_route(
            &RouteInput { title: "OpenAloud - legal audit", ..Default::default() },
            &policy,
        );
        assert_eq!(audit.agent, "claude");
        assert_eq!(audit.reason, RouteReason::WorkloadClaudeStrength);
    }

    #[test]
    fn defaults_keep_both_the_daily_cap_switch_and_the_routing() {
        let d = AgentTasks::default();
        assert!(!d.daily_cap_on, "PR #6: the daily cap is off by default");
        assert_eq!(d.routing, AgentRouting::default());
        assert_eq!(d.limits(), (None, 2));
        // Saved before either field existed: cap off, default routing, number kept.
        let old: AgentTasks = serde_json::from_str(r#"{"own_agents":true,"daily_cap":50,"concurrent":4}"#).unwrap();
        assert!(!old.daily_cap_on);
        assert_eq!(old.routing, AgentRouting::default());
        assert_eq!((old.daily_cap, old.limits()), (50, (None, 4)));
        let back: AgentTasks = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn old_agent_tasks_json_without_routing_deserializes_with_defaults() {
        let old = r#"{"own_agents":true,"billing":"claude_login","daily_cap":50,"concurrent":4}"#;
        let parsed: AgentTasks = serde_json::from_str(old).unwrap();
        assert!(parsed.own_agents);
        assert_eq!(parsed.billing, Billing::ClaudeLogin);
        assert_eq!(parsed.daily_cap, 50);
        assert_eq!(parsed.concurrent, 4);
        assert_eq!(parsed.routing, AgentRouting::default());
    }
}
