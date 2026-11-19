//! Learning loop: episodes -> reflection -> scored, human-editable patterns.
//!
//! Signals, strongest first: the user replacing a plan (override), task and
//! test pass/fail, explicit thumbs up/down, time compared to similar tasks.
//! Patterns used in a plan gain confidence when its work succeeds and lose it
//! on failure or override; unused patterns decay weekly and are pruned.

mod episodes;
mod patterns;
mod reflector;
pub mod skills;

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use reflector::should_reflect;

use crate::llm::Router;
use crate::model::{Goal, Outcome, Task, str_enum};
use crate::planner::{self, PlanResult};
use crate::store::{Completion, LlmCall, Store};

/// Embedding similarity above which a new pattern is merged into an existing one.
pub const MERGE_SIMILARITY: f32 = 0.9;
pub const SUCCESS_BONUS: f64 = 0.1;
pub const FAILURE_PENALTY: f64 = 0.2;
pub const DECAY_PER_WEEK: f64 = 0.05;
pub const PRUNE_BELOW: f64 = 0.2;
/// Patterns less similar than this to the query are not offered to the planner.
pub const MIN_RELEVANCE: f32 = 0.25;

str_enum!(Scope {
    Global => "global",
    Repo => "repo",
    Language => "language",
    Site => "site",
});

str_enum!(PatternStatus {
    Pending => "pending",
    Approved => "approved",
    Rejected => "rejected",
});

str_enum!(Origin {
    Learned => "learned",
    User => "user",
});

str_enum!(EpisodeKind {
    Task => "task",
    Replan => "replan",
    Feedback => "feedback",
    WebTest => "web_test",
});

str_enum!(EpisodeOutcome {
    Pass => "pass",
    Fail => "fail",
    Corrected => "corrected",
    Up => "up",
    Down => "down",
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pattern {
    pub id: String,
    /// When the pattern applies.
    pub trigger: String,
    /// What to do then.
    pub guidance: String,
    pub scope: Scope,
    /// Domain, repo name or language for non-global scopes.
    pub scope_value: String,
    pub confidence: f64,
    pub status: PatternStatus,
    pub origin: Origin,
    pub source_episode_ids: Vec<i64>,
    pub uses: i64,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewPattern {
    pub trigger: String,
    pub guidance: String,
    pub scope: Scope,
    pub scope_value: String,
    pub confidence: f64,
    pub status: PatternStatus,
    pub origin: Origin,
    pub source_episode_ids: Vec<i64>,
}

#[derive(Debug, Clone)]
pub enum AddOutcome {
    Added(Pattern),
    /// Near-duplicate of an existing pattern, which was reinforced instead.
    Merged(Pattern),
    /// Near-duplicate of a pattern the user rejected; nothing changed.
    Rejected(Pattern),
}

impl AddOutcome {
    pub fn pattern(&self) -> &Pattern {
        match self {
            Self::Added(p) | Self::Merged(p) | Self::Rejected(p) => p,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Episode {
    pub id: i64,
    pub kind: EpisodeKind,
    pub goal_id: Option<String>,
    pub task_id: Option<String>,
    pub outcome: EpisodeOutcome,
    /// Human-readable account of what happened; this is what the reflector reads.
    pub summary: String,
    pub details: Value,
    pub duration_secs: Option<i64>,
    pub patterns_used: Vec<String>,
    pub reflected_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewEpisode {
    pub kind: EpisodeKind,
    pub goal_id: Option<String>,
    pub task_id: Option<String>,
    pub outcome: EpisodeOutcome,
    pub summary: String,
    /// Short text embedded for "similar episode" lookups (e.g. the task title).
    pub embed_text: String,
    pub details: Value,
    pub duration_secs: Option<i64>,
    pub patterns_used: Vec<String>,
}

/// Which non-global patterns apply.
#[derive(Debug, Clone, Default)]
pub struct MatchContext {
    pub text: String,
    pub repo: Option<String>,
    pub languages: Vec<String>,
}

impl MatchContext {
    pub fn for_goal(goal: &Goal) -> Self {
        Self {
            text: format!("{}\n{}", goal.title, goal.description),
            repo: goal.repo.clone(),
            languages: goal.languages.clone(),
        }
    }

    pub fn applies(&self, p: &Pattern) -> bool {
        let value = p.scope_value.to_lowercase();
        match p.scope {
            Scope::Global => true,
            Scope::Repo => self.repo.as_ref().is_some_and(|r| r.to_lowercase() == value),
            Scope::Language => {
                self.languages.iter().any(|l| l.to_lowercase() == value) || contains_word(&self.text, &value)
            }
            Scope::Site => !value.is_empty() && self.text.to_lowercase().contains(&value),
        }
    }
}

fn contains_word(text: &str, word: &str) -> bool {
    !word.is_empty() && text.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == word)
}

/// What the learning loop did after an event.
#[derive(Debug, Default)]
pub struct LearnReport {
    pub episode_id: i64,
    /// Patterns whose confidence changed because they were used.
    pub reinforced: Vec<String>,
    pub penalized: Vec<String>,
    pub changes: Vec<AddOutcome>,
    /// Reflection was attempted but failed; the episode stays queued for `cs reflect`.
    pub reflect_error: Option<String>,
    pub pruned: usize,
}

/// Record a task attempt as an episode, score the patterns its plan used,
/// and reflect when the episode carries a learning signal.
pub async fn after_task_result(
    store: &mut Store,
    router: &Router,
    c: &Completion,
    notes: &str,
    reflect: bool,
) -> Result<LearnReport> {
    let task = &c.task;
    let goal = store.goal(&task.goal_id)?;
    let used = store.goal_patterns(&goal.id)?;
    let outcome = if task.status == crate::model::TaskStatus::Done { Outcome::Pass } else { Outcome::Fail };
    let mut report = LearnReport::default();
    match outcome {
        Outcome::Pass => {
            store.adjust_patterns(&used, SUCCESS_BONUS, true)?;
            report.reinforced = used.clone();
        }
        Outcome::Fail => {
            store.adjust_patterns(&used, -FAILURE_PENALTY, true)?;
            report.penalized = used.clone();
        }
    }

    let duration_secs = match (task.started_at, task.completed_at) {
        (Some(s), Some(e)) if outcome == Outcome::Pass => Some((e - s).num_seconds().max(0)),
        _ => None,
    };
    let attempts = store.attempts(&task.id)?;
    let similar = match crate::embed::embed(&task.title) {
        Ok(v) => store.similar_task_durations(&v)?,
        Err(_) => Vec::new(),
    };
    let summary = task_summary(&goal, task, outcome, c.attempt_number, notes, duration_secs, &similar);
    let details = json!({
        "criteria": task.criteria,
        "estimate_minutes": task.estimate_minutes,
        "attempts": attempts,
        "similar_durations_secs": similar,
    });
    report.episode_id = store.record_episode(&NewEpisode {
        kind: EpisodeKind::Task,
        goal_id: Some(goal.id.clone()),
        task_id: Some(task.id.clone()),
        outcome: match outcome {
            Outcome::Pass => EpisodeOutcome::Pass,
            Outcome::Fail => EpisodeOutcome::Fail,
        },
        summary,
        embed_text: task.title.clone(),
        details,
        duration_secs,
        patterns_used: used,
    })?;
    finish(store, router, &mut report, reflect).await?;
    Ok(report)
}

/// Replace the unfinished plan of a goal. Counts as an override of the old
/// plan: its patterns are penalised and, if the local model wrote it, the
/// local planning route is charged a failure.
pub async fn replan(
    store: &mut Store,
    router: &Router,
    goal_id: &str,
    reason: &str,
    reflect: bool,
) -> Result<(PlanResult, LearnReport)> {
    let goal = store.goal(goal_id)?;
    let old_tasks: Vec<Task> = store.tasks_for_goal(goal_id)?;
    let old_patterns = store.goal_patterns(goal_id)?;
    let result = planner::plan_goal(store, router, goal_id, true).await?;

    let mut report = LearnReport::default();
    store.adjust_patterns(&old_patterns, -FAILURE_PENALTY, false)?;
    report.penalized = old_patterns.clone();
    charge_planner(store, &goal, "plan replaced by the user")?;

    let open_old: Vec<&str> = old_tasks.iter().filter(|t| !t.status.is_closed()).map(|t| t.title.as_str()).collect();
    let new: Vec<&str> = result.tasks.iter().map(|t| t.title.as_str()).collect();
    let mut summary = format!("The user replaced the plan for goal \"{}\".\n", goal.title);
    if !reason.trim().is_empty() {
        summary.push_str(&format!("User's reason: {}\n", reason.trim()));
    }
    summary.push_str(&format!("Replaced tasks:\n- {}\nNew tasks:\n- {}\n", open_old.join("\n- "), new.join("\n- ")));
    report.episode_id = store.record_episode(&NewEpisode {
        kind: EpisodeKind::Replan,
        goal_id: Some(goal.id.clone()),
        task_id: None,
        outcome: EpisodeOutcome::Corrected,
        summary,
        embed_text: goal.title.clone(),
        details: json!({"reason": reason, "replaced": open_old, "new": new, "old_planned_by": goal.planned_by}),
        duration_secs: None,
        patterns_used: old_patterns,
    })?;
    finish(store, router, &mut report, reflect).await?;
    Ok((result, report))
}

/// Thumbs up/down on a task or goal.
pub async fn feedback(
    store: &mut Store,
    router: &Router,
    target_id: &str,
    up: bool,
    notes: &str,
    reflect: bool,
) -> Result<LearnReport> {
    let (goal, task) = match store.task(target_id) {
        Ok(t) => (store.goal(&t.goal_id)?, Some(t)),
        Err(_) => (store.goal(target_id)?, None),
    };
    let used = store.goal_patterns(&goal.id)?;
    let mut report = LearnReport::default();
    if up {
        store.adjust_patterns(&used, SUCCESS_BONUS, false)?;
        report.reinforced = used.clone();
    } else {
        store.adjust_patterns(&used, -FAILURE_PENALTY, false)?;
        report.penalized = used.clone();
        if task.is_none() {
            charge_planner(store, &goal, "plan rated down by the user")?;
        }
    }
    let what = match &task {
        Some(t) => format!("task \"{}\" (goal \"{}\")", t.title, goal.title),
        None => format!("the plan for goal \"{}\"", goal.title),
    };
    let mut summary = format!("The user rated {what} {}.\n", if up { "thumbs up" } else { "thumbs down" });
    if !notes.trim().is_empty() {
        summary.push_str(&format!("User's comment: {}\n", notes.trim()));
    }
    report.episode_id = store.record_episode(&NewEpisode {
        kind: EpisodeKind::Feedback,
        goal_id: Some(goal.id.clone()),
        task_id: task.as_ref().map(|t| t.id.clone()),
        outcome: if up { EpisodeOutcome::Up } else { EpisodeOutcome::Down },
        summary,
        embed_text: task.as_ref().map_or(goal.title.clone(), |t| t.title.clone()),
        details: json!({"notes": notes}),
        duration_secs: None,
        patterns_used: used,
    })?;
    finish(store, router, &mut report, reflect).await?;
    Ok(report)
}

/// A rule written by the user: approved immediately, high confidence.
pub fn learn_rule(
    store: &mut Store,
    trigger: &str,
    guidance: &str,
    scope: Scope,
    scope_value: &str,
) -> Result<AddOutcome> {
    store.add_pattern(&NewPattern {
        trigger: trigger.trim().to_string(),
        guidance: guidance.trim().to_string(),
        scope,
        scope_value: scope_value.trim().to_lowercase(),
        confidence: 0.8,
        status: PatternStatus::Approved,
        origin: Origin::User,
        source_episode_ids: Vec::new(),
    })
}

/// Reflect on every episode still waiting for it (e.g. after being offline).
pub async fn reflect_pending(store: &mut Store, router: &Router) -> Result<Vec<(i64, Result<Vec<AddOutcome>>)>> {
    let mut out = Vec::new();
    for ep in store.unreflected_episodes()? {
        let r = reflector::reflect_episode(store, router, &ep).await;
        out.push((ep.id, r));
    }
    Ok(out)
}

/// Maintenance and (if the episode warrants it) reflection for an episode
/// recorded elsewhere, e.g. a web test.
pub async fn reflect_after(store: &mut Store, router: &Router, episode_id: i64, reflect: bool) -> Result<LearnReport> {
    let mut report = LearnReport { episode_id, ..Default::default() };
    finish(store, router, &mut report, reflect).await?;
    Ok(report)
}

async fn finish(store: &mut Store, router: &Router, report: &mut LearnReport, reflect: bool) -> Result<()> {
    let (_, pruned) = store.maintain_patterns(Utc::now())?;
    report.pruned = pruned;
    let ep = store.episode(report.episode_id)?;
    if !should_reflect(&ep) {
        store.mark_reflected(ep.id)?;
    } else if reflect {
        match reflector::reflect_episode(store, router, &ep).await {
            Ok(changes) => report.changes = changes,
            Err(e) => report.reflect_error = Some(format!("{e:#}")),
        }
    }
    Ok(())
}

/// A user override of a plan counts as a failure of the backend that wrote it,
/// which steers hybrid routing for future plans.
fn charge_planner(store: &Store, goal: &Goal, why: &str) -> Result<()> {
    if let Some(backend) = &goal.planned_by {
        store.record_llm_call(&LlmCall {
            purpose: "plan",
            backend,
            model: "",
            ok: false,
            error: Some(why),
            input_tokens: None,
            output_tokens: None,
            duration_ms: 0,
        })?;
    }
    Ok(())
}

fn task_summary(
    goal: &Goal,
    task: &Task,
    outcome: Outcome,
    attempt: i64,
    notes: &str,
    duration_secs: Option<i64>,
    similar_secs: &[i64],
) -> String {
    let mut s = format!("Goal: {}\nTask: {}\n", goal.title, task.title);
    if !task.description.is_empty() {
        s.push_str(&format!("Description: {}\n", task.description));
    }
    for c in &task.criteria {
        s.push_str(&format!("Acceptance criterion: {}\n", c.text));
    }
    s.push_str(&format!("Result: {} (attempt {attempt})\n", outcome));
    if !notes.trim().is_empty() {
        s.push_str(&format!("Notes: {}\n", notes.trim()));
    }
    if let Some(d) = duration_secs {
        s.push_str(&format!("Took {} min", d / 60));
        if let Some(est) = task.estimate_minutes {
            s.push_str(&format!(" (estimate {est} min)"));
        }
        if let Some(m) = median(similar_secs) {
            s.push_str(&format!("; similar past tasks took a median of {} min", m / 60));
        }
        s.push('\n');
    }
    s
}

pub(crate) fn median(v: &[i64]) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    let mut v = v.to_vec();
    v.sort_unstable();
    Some(v[v.len() / 2])
}

#[cfg(test)]
mod tests;
