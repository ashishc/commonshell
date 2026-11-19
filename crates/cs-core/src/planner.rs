//! Planner: goal -> tasks/subtasks with dependencies and acceptance criteria.

use std::collections::HashSet;

use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::graph::{self, Node};
use crate::learn::{MatchContext, Pattern};
use crate::llm::{BackendKind, JsonRequest, Purpose, Router};
use crate::model::{Task, TaskStatus};
use crate::store::{NewTask, PlanTemplate, Store};

const MAX_TASKS: usize = 40;

#[derive(Debug, Clone, Deserialize)]
pub struct PlanOutput {
    pub tasks: Vec<PlannedTask>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlannedTask {
    pub key: String,
    pub title: String,
    pub description: String,
    /// Parent task key, or "" for a top-level task.
    pub parent: String,
    pub depends_on: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub estimate_minutes: i64,
}

/// Learned patterns offered to the planner per goal.
const PATTERNS_PER_PLAN: usize = 5;

pub fn plan_schema() -> Value {
    let string_list = json!({"type": "array", "items": {"type": "string"}});
    json!({
        "type": "object",
        "properties": {
            "tasks": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "key": {"type": "string", "description": "Short unique snake_case id"},
                        "title": {"type": "string", "description": "Imperative, under 80 characters"},
                        "description": {"type": "string"},
                        "parent": {"type": "string", "description": "Parent task key, or empty string for top-level"},
                        "depends_on": string_list,
                        "acceptance_criteria": string_list,
                        "estimate_minutes": {"type": "integer"}
                    },
                    "required": ["key", "title", "description", "parent", "depends_on", "acceptance_criteria", "estimate_minutes"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["tasks"],
        "additionalProperties": false
    })
}

const SYSTEM_PROMPT: &str = "\
You are the planner inside a personal task agent. Break the user's goal into concrete tasks one person can work through.

Rules:
- Use 2-12 top-level tasks. Split a task into subtasks (at most 6, one level deep) only when it has clearly separate steps.
- Each task without subtasks should take roughly 15-240 minutes. estimate_minutes is your best guess.
- Every task needs 1-4 acceptance criteria that can be checked objectively (a command succeeds, a page shows X, a test passes). Avoid vague criteria like \"works well\".
- depends_on lists keys of tasks that must be finished first. Include only real ordering constraints so independent work can proceed in parallel. Depending on a task that has subtasks waits for all of them. A task must never depend on its own parent or its own subtask.
- parent is the key of the parent task, or an empty string for a top-level task.
- keys are short, unique, snake_case.
- List tasks in the order you would do them.
- Do not repeat work listed as already completed.
- Learned patterns come from the user's past work and corrections. Follow them where they apply.";

fn build_user_prompt(title: &str, description: &str, done: &[Task], patterns: &[Pattern]) -> String {
    let mut p = format!("Goal: {title}\n");
    if !description.is_empty() {
        p.push_str(&format!("Details: {description}\n"));
    }
    if !done.is_empty() {
        p.push_str("\nAlready completed:\n");
        for t in done {
            p.push_str(&format!("- {}\n", t.title));
        }
    }
    if !patterns.is_empty() {
        p.push_str("\nLearned patterns:\n");
        for h in patterns {
            p.push_str(&format!("- When {}: {}\n", h.trigger, h.guidance));
        }
    }
    p
}

/// Structural and content checks; a failure makes the router escalate.
pub fn check_plan(plan: &PlanOutput) -> Result<()> {
    if plan.tasks.is_empty() {
        bail!("plan has no tasks");
    }
    if plan.tasks.len() > MAX_TASKS {
        bail!("plan has {} tasks (max {MAX_TASKS})", plan.tasks.len());
    }
    let parents: HashSet<&str> = plan.tasks.iter().map(|t| t.parent.as_str()).filter(|p| !p.is_empty()).collect();
    for t in &plan.tasks {
        if t.key.trim().is_empty() || t.title.trim().is_empty() {
            bail!("task with empty key or title");
        }
        let is_leaf = !parents.contains(t.key.as_str());
        if is_leaf && t.acceptance_criteria.iter().all(|c| c.trim().is_empty()) {
            bail!("task {:?} has no acceptance criteria", t.key);
        }
    }
    graph::validate(&nodes(plan))
}

fn nodes(plan: &PlanOutput) -> Vec<Node<'_>> {
    plan.tasks
        .iter()
        .map(|t| Node {
            key: &t.key,
            parent: (!t.parent.is_empty()).then_some(t.parent.as_str()),
            deps: t.depends_on.iter().map(String::as_str).collect(),
        })
        .collect()
}

#[derive(Debug)]
pub struct PlanResult {
    pub tasks: Vec<Task>,
    pub backend: BackendKind,
    pub model: String,
    pub escalations: Vec<(BackendKind, String)>,
    /// Ids of the learned patterns included in the prompt.
    pub patterns_used: Vec<String>,
    /// Fast-tracked: the earlier goal whose plan was reused, and how alike they are.
    pub from_template: Option<(String, f32)>,
}

/// How alike a new goal must be to an earlier one to reuse its plan.
pub const TEMPLATE_MATCH: f32 = 0.85;

/// A template's plan for a new goal. When the two goals differ by exactly one
/// word (`cs-team` for `cs-sync`), that word is swapped throughout.
pub fn instantiate(template: &PlanTemplate, new_text: &str) -> Vec<NewTask> {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| c.is_whitespace() || ",.;:!?()\"'`".contains(c))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (old, new) = (words(&template.goal_text), words(new_text));
    let only_old: Vec<&String> = old.iter().filter(|w| !new.contains(w)).collect();
    let only_new: Vec<&String> = new.iter().filter(|w| !old.contains(w)).collect();
    let swap = |s: &str| -> String {
        match (only_old.as_slice(), only_new.as_slice()) {
            ([from], [to]) => {
                // Whole words only.
                let mut out = String::new();
                let mut rest = s;
                while let Some(i) = rest.find(from.as_str()) {
                    let before_ok = rest[..i].chars().last().is_none_or(|c| !c.is_alphanumeric() && c != '-' && c != '_');
                    let after = &rest[i + from.len()..];
                    let after_ok = after.chars().next().is_none_or(|c| !c.is_alphanumeric() && c != '-' && c != '_');
                    out.push_str(&rest[..i]);
                    out.push_str(if before_ok && after_ok { to } else { from });
                    rest = after;
                }
                out.push_str(rest);
                out
            }
            _ => s.to_string(),
        }
    };
    template
        .tasks
        .iter()
        .map(|t| NewTask {
            title: swap(&t.title),
            description: swap(&t.description),
            criteria: t.criteria.iter().map(|c| swap(c)).collect(),
            ..t.clone()
        })
        .collect()
}

pub async fn plan_goal(store: &mut Store, router: &Router, goal_id: &str, replace: bool) -> Result<PlanResult> {
    let goal = store.goal(goal_id)?;
    let existing = store.tasks_for_goal(goal_id)?;
    if !existing.is_empty() {
        if !replace {
            bail!("goal {goal_id} already has tasks; use --replace to replan the unfinished ones");
        }
        store.delete_open_tasks(goal_id)?;
    }
    let done: Vec<Task> =
        store.tasks_for_goal(goal_id)?.into_iter().filter(|t| t.status == TaskStatus::Done).collect();
    if replace {
        // Replanning a reused plan: it didn't fit.
        store.template_failed(goal_id)?;
    }

    // Fast-track: a goal like one that went well before reuses its plan, with
    // no model call. Not for replans, which want a fresh plan.
    let text = crate::store::goal_text(&goal.title, &goal.description);
    if !replace
        && done.is_empty()
        && let Ok(Some((template, sim))) = store.match_template(&text, goal.repo.as_deref(), TEMPLATE_MATCH)
    {
        let tasks = store.insert_tasks(goal_id, &instantiate(&template, &text))?;
        store.use_template(goal_id, &template.id)?;
        store.set_goal_planned_by(goal_id, BackendKind::Cache.as_str())?;
        let source = store.goal(&template.source_goal).map_or(template.goal_text.clone(), |g| g.title);
        return Ok(PlanResult {
            tasks,
            backend: BackendKind::Cache,
            model: String::new(),
            escalations: Vec::new(),
            patterns_used: Vec::new(),
            from_template: Some((source, sim)),
        });
    }

    let ctx = MatchContext::for_goal(&goal);
    let hints: Vec<Pattern> =
        store.search_patterns(&ctx.text, &ctx, PATTERNS_PER_PLAN)?.into_iter().map(|(p, _)| p).collect();
    let req = JsonRequest {
        purpose: Purpose::Plan,
        system: SYSTEM_PROMPT.to_string(),
        user: build_user_prompt(&goal.title, &goal.description, &done, &hints),
        schema: plan_schema(),
        max_tokens: 16000,
        images: Vec::new(),
    };
    let routed = router.run::<PlanOutput>(store, &req, check_plan).await?;

    let plan = routed.value;
    let new_tasks: Vec<NewTask> = graph::ordered_indices(&nodes(&plan))
        .into_iter()
        .map(|i| {
            let t = &plan.tasks[i];
            NewTask {
                key: t.key.clone(),
                parent_key: (!t.parent.is_empty()).then(|| t.parent.clone()),
                title: t.title.trim().to_string(),
                description: t.description.trim().to_string(),
                depends_on: t.depends_on.clone(),
                criteria: t.acceptance_criteria.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect(),
                estimate_minutes: (t.estimate_minutes > 0).then_some(t.estimate_minutes),
            }
        })
        .collect();
    let tasks = store.insert_tasks(goal_id, &new_tasks)?;
    let patterns_used: Vec<String> = hints.iter().map(|p| p.id.clone()).collect();
    store.set_goal_patterns(goal_id, &patterns_used)?;
    store.set_goal_planned_by(goal_id, routed.backend.as_str())?;
    Ok(PlanResult {
        tasks,
        backend: routed.backend,
        model: routed.model,
        escalations: routed.escalations,
        patterns_used,
        from_template: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LlmMode;
    use crate::llm::{Backend, MockBackend};
    use crate::model::Outcome;

    fn task(key: &str, parent: &str, deps: &[&str]) -> Value {
        json!({
            "key": key, "title": format!("Do {key}"), "description": "", "parent": parent,
            "depends_on": deps, "acceptance_criteria": [format!("{key} verified")], "estimate_minutes": 30
        })
    }

    #[tokio::test]
    async fn plans_and_escalates_on_invalid_local_plan() {
        let mut store = Store::open_in_memory().unwrap();
        let goal = store.create_goal("Dark mode", "", &Default::default()).unwrap();
        // Local plan has a cycle; Claude's is valid. Subtask listed before its parent on purpose.
        let bad = json!({"tasks": [task("a", "", &["b"]), task("b", "", &["a"])]});
        let good = json!({"tasks": [task("ui1", "ui", &[]), task("ui", "", &[]), task("persist", "", &["ui"])]});
        let router = Router::new(
            LlmMode::Hybrid,
            Some(Backend::Mock(MockBackend::new([Ok(bad)]))),
            Some(Backend::Mock(MockBackend::new([Ok(good)]))),
        );
        let r = plan_goal(&mut store, &router, &goal.id, false).await.unwrap();
        assert_eq!(r.backend, BackendKind::Claude);
        assert!(r.escalations[0].1.contains("cycle"));
        let titles: Vec<_> = r.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Do ui", "Do ui1", "Do persist"]);
        assert_eq!(r.tasks[1].parent_id.as_deref(), Some(r.tasks[0].id.as_str()));
        assert_eq!(r.tasks[2].depends_on, vec![r.tasks[0].id.clone()]);

        // Replanning without --replace is refused.
        assert!(plan_goal(&mut store, &router, &goal.id, false).await.is_err());
    }

    #[test]
    fn rejects_leaf_without_criteria() {
        let mut t = task("a", "", &[]);
        t["acceptance_criteria"] = json!([]);
        let plan: PlanOutput = serde_json::from_value(json!({"tasks": [t]})).unwrap();
        assert!(check_plan(&plan).is_err());
    }

    #[test]
    fn prompt_includes_patterns() {
        let mut store = Store::open_in_memory().unwrap();
        let p = crate::learn::learn_rule(&mut store, "testing site X", "wait for #app[data-ready]", crate::learn::Scope::Global, "")
            .unwrap();
        let prompt = build_user_prompt("G", "", &[], &[p.pattern().clone()]);
        assert!(prompt.contains("When testing site X: wait for #app[data-ready]"));
    }

    #[tokio::test]
    async fn a_goal_like_one_that_went_well_reuses_its_plan() {
        let mut store = Store::open_in_memory().unwrap();
        let ctx = crate::store::GoalContext { repo: Some("commonshell".into()), ..Default::default() };
        let step = |key: &str, title: &str, deps: &[&str]| {
            json!({"key": key, "title": title, "description": format!("{title} in cs-team"), "parent": "",
                "depends_on": deps, "acceptance_criteria": [format!("cs-team tests pass after: {title}")], "estimate_minutes": 20})
        };
        let plan = json!({"tasks": [
            step("read", "Read the cs-team sync loop", &[]),
            step("retry", "Add retries with backoff to cs-team sync", &["read"]),
            step("test", "Test cs-team retries", &["retry"]),
        ]});
        let router = Router::new(LlmMode::Claude, None, Some(Backend::Mock(MockBackend::new([Ok(plan)]))));
        let first = store.create_goal("Add retries to cs-team sync", "Retry failed syncs with backoff", &ctx).unwrap();
        let r = plan_goal(&mut store, &router, &first.id, false).await.unwrap();
        assert_eq!(r.backend, BackendKind::Claude);
        for t in &r.tasks {
            store.complete_task(&t.id, Outcome::Pass, "").unwrap();
        }

        // A goal like it, for another crate: planned from the template, with
        // the crate name swapped, and no model call (the mock has nothing left).
        let empty = Router::new(LlmMode::Claude, None, Some(Backend::Mock(MockBackend::new([]))));
        let second = store.create_goal("Add retries to cs-sync sync", "Retry failed syncs with backoff", &ctx).unwrap();
        let r = plan_goal(&mut store, &empty, &second.id, false).await.unwrap();
        assert_eq!(r.backend, BackendKind::Cache);
        let (from, sim) = r.from_template.clone().unwrap();
        assert_eq!(from, "Add retries to cs-team sync");
        assert!(sim >= TEMPLATE_MATCH, "{sim}");
        let titles: Vec<_> = r.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Read the cs-sync sync loop", "Add retries with backoff to cs-sync sync", "Test cs-sync retries"]);
        assert_eq!(r.tasks[1].depends_on, vec![r.tasks[0].id.clone()], "dependencies carry over");
        assert_eq!(r.tasks[2].criteria[0].text, "cs-sync tests pass after: Test cs-sync retries");
        assert_eq!(store.goal(&second.id).unwrap().planned_by.as_deref(), Some("cache"));

        // Something unrelated still goes to the model.
        let other = store.create_goal("Write the release notes", "", &ctx).unwrap();
        assert!(plan_goal(&mut store, &empty, &other.id, false).await.is_err(), "no template, so the (empty) model is asked");

        // A different repository doesn't reuse it.
        let elsewhere = crate::store::GoalContext { repo: Some("other-repo".into()), ..Default::default() };
        let g = store.create_goal("Add retries to cs-team sync", "Retry failed syncs with backoff", &elsewhere).unwrap();
        assert!(plan_goal(&mut store, &empty, &g.id, false).await.is_err());

        // Failures count against it: once they outweigh the successes it stops being used.
        let tid = r.tasks[0].id.clone();
        store.complete_task(&tid, Outcome::Fail, "wrong file").unwrap();
        store.complete_task(&tid, Outcome::Fail, "still wrong").unwrap();
        let third = store.create_goal("Add retries to cs-core sync", "Retry failed syncs with backoff", &ctx).unwrap();
        assert!(plan_goal(&mut store, &empty, &third.id, false).await.is_err(), "a failing template isn't reused");
    }
}
