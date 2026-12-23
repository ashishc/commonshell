//! The app's command API, shared by the Tauri shell and `cs serve`.
//! Every command takes a JSON object and returns a JSON value.

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde_json::{Map, Value, json};

use crate::config;
use crate::learn::{self, AddOutcome, PatternStatus, Scope};
use crate::llm::Router;
use crate::model::{GoalStatus, Outcome, Task, TaskStatus};
use crate::planner;
use crate::store::{GoalContext, NewTask, Store};

pub async fn dispatch(store: &mut Store, router: &Router, name: &str, args: &Value) -> Result<Value> {
    if let Some(r) = crate::studio::dispatch(name, args).await {
        return r;
    }
    let empty = Map::new();
    let a = args.as_object().unwrap_or(&empty);
    Ok(match name {
        "status" => {
            let pending = store.patterns(&[PatternStatus::Pending])?.len();
            json!({"claude": router.has_claude(), "pending_patterns": pending})
        }
        "today" => {
            let count = a.get("count").and_then(Value::as_u64).unwrap_or(20).min(100) as usize;
            let tasks = store.next_tasks(None, count)?;
            json!({"tasks": tasks.iter().map(|t| task_view(store, t)).collect::<Result<Vec<_>>>()?})
        }
        "goals" => {
            let include_done = a.get("include_done").and_then(Value::as_bool).unwrap_or(false);
            let include_archived = a.get("include_archived").and_then(Value::as_bool).unwrap_or(false);
            let goals = store
                .goals_with(include_done, include_archived)?
                .into_iter()
                .map(|g| Ok(json!({"tasks": store.tasks_for_goal(&g.id)?, "goal": g})))
                .collect::<Result<Vec<_>>>()?;
            json!({"goals": goals})
        }
        "add_goal" => {
            let text = str_arg(a, "text")?;
            let (title, description) = match text.split_once('\n') {
                Some((t, d)) => (t.trim(), d.trim()),
                None => (text.trim(), ""),
            };
            json!({"goal": store.create_goal(title, description, &GoalContext::default())?})
        }
        "plan_goal" => {
            let r = planner::plan_goal(store, router, &str_arg(a, "goal_id")?, false).await?;
            json!({"backend": r.backend.as_str(), "model": r.model, "tasks": r.tasks, "patterns_used": r.patterns_used,
                "from_goal": r.from_template.as_ref().map(|(g, _)| g)})
        }
        "complete_task" => {
            let outcome: Outcome = str_arg(a, "result")?.parse()?;
            let notes = a.get("notes").and_then(Value::as_str).unwrap_or_default();
            let c = store.complete_task(&str_arg(a, "task_id")?, outcome, notes)?;
            let report = learn::after_task_result(store, router, &c, notes, true).await?;
            json!({
                "task": c.task,
                "goal_closed": c.goal_closed,
                "learned": report.changes.iter().filter_map(|ch| match ch {
                    AddOutcome::Added(p) => Some(p),
                    _ => None,
                }).collect::<Vec<_>>(),
            })
        }
        // One task added by hand to a project (a goal), at the end of its list.
        "add_task" => {
            let goal_id = str_arg(a, "goal_id")?;
            let title = str_arg(a, "title")?;
            if title.trim().is_empty() {
                bail!("a task needs a title");
            }
            let criteria = a
                .get("criteria")
                .and_then(Value::as_array)
                .map(|c| c.iter().filter_map(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect())
                .unwrap_or_default();
            let task = NewTask {
                key: "new".into(),
                parent_key: None,
                title: title.trim().to_string(),
                description: a.get("description").and_then(Value::as_str).unwrap_or_default().trim().to_string(),
                depends_on: Vec::new(),
                criteria,
                estimate_minutes: None,
            };
            let added = store.insert_tasks(&goal_id, &[task])?;
            json!({"task": added.into_iter().next().context("the task wasn't added")?})
        }
        // Finish, archive or reopen a project.
        "set_goal_status" => {
            let id = str_arg(a, "goal_id")?;
            let status: GoalStatus = str_arg(a, "status")?.parse()?;
            store.set_goal_status(&id, status)?;
            json!({"goal": store.goal(&id)?})
        }
        "set_status" => {
            let status: TaskStatus = str_arg(a, "status")?.parse()?;
            json!({"task": store.set_task_status(&str_arg(a, "task_id")?, status)?})
        }
        // Rename a task, or replace its context (what's needed to continue it).
        "update_task" => {
            let title = a.get("title").and_then(Value::as_str);
            let context = a.get("context").and_then(Value::as_str);
            json!({"task": store.update_task(&str_arg(a, "task_id")?, title, context)?})
        }
        // A task's attempts, newest last (each pass or fail with its notes).
        "task_history" => json!({"attempts": store.attempts(&str_arg(a, "task_id")?)?}),
        "feedback" => {
            let up = a.get("up").and_then(Value::as_bool).context("missing argument \"up\"")?;
            let notes = a.get("notes").and_then(Value::as_str).unwrap_or_default();
            let r = learn::feedback(store, router, &str_arg(a, "id")?, up, notes, true).await?;
            json!({"episode_id": r.episode_id})
        }
        "patterns" => {
            let statuses: Vec<PatternStatus> = match a.get("statuses").and_then(Value::as_array) {
                Some(list) => list.iter().filter_map(Value::as_str).map(str::parse).collect::<Result<_>>()?,
                None => vec![PatternStatus::Pending, PatternStatus::Approved],
            };
            json!({"patterns": store.patterns(&statuses)?})
        }
        "pattern_action" => {
            let id = str_arg(a, "id")?;
            match str_arg(a, "action")?.as_str() {
                "approve" => json!({"pattern": store.set_pattern_status(&id, PatternStatus::Approved)?}),
                "reject" => json!({"pattern": store.set_pattern_status(&id, PatternStatus::Rejected)?}),
                "delete" => {
                    store.delete_pattern(&id)?;
                    json!({"deleted": id})
                }
                other => bail!("unknown pattern action {other:?}"),
            }
        }
        "edit_pattern" => {
            let id = str_arg(a, "id")?;
            let s = |k: &str| a.get(k).and_then(Value::as_str);
            let scope = match s("scope") {
                Some(kind) => Some((kind.parse::<Scope>()?, s("scope_value").unwrap_or_default())),
                None => None,
            };
            json!({"pattern": store.edit_pattern(&id, s("trigger"), s("guidance"), scope)?})
        }
        "test_runs" => {
            let count = a.get("count").and_then(Value::as_u64).unwrap_or(20).min(100) as usize;
            json!({"runs": store.test_runs(count)?})
        }
        "screenshot" => {
            // Only files under the screenshots directory may be read.
            let root = config::data_dir()?.join("screenshots").canonicalize().context("no screenshots yet")?;
            let path = std::path::PathBuf::from(str_arg(a, "path")?).canonicalize().context("screenshot not found")?;
            if !path.starts_with(&root) || path.extension().is_none_or(|e| e != "png") {
                bail!("not a screenshot");
            }
            let png = std::fs::read(&path)?;
            json!({"data_url": format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))})
        }
        other => bail!("unknown command {other:?}"),
    })
}

/// A task plus the titles the UI shows next to it.
fn task_view(store: &Store, t: &Task) -> Result<Value> {
    let goal = store.goal(&t.goal_id)?;
    let parent = t.parent_id.as_deref().map(|p| store.task(p)).transpose()?;
    let mut v = serde_json::to_value(t)?;
    v["goal_title"] = json!(goal.title);
    v["parent_title"] = json!(parent.map(|p| p.title));
    Ok(v)
}

fn str_arg(a: &Map<String, Value>, key: &str) -> Result<String> {
    match a.get(key).and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => Ok(s.to_string()),
        _ => bail!("missing argument {key:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LlmMode;
    use crate::llm::{Backend, MockBackend};

    #[tokio::test]
    async fn add_plan_today_complete() {
        let mut s = Store::open_in_memory().unwrap();
        let plan = json!({"tasks": [
            {"key": "a", "title": "Write it", "description": "", "parent": "", "depends_on": [], "acceptance_criteria": ["ok"], "estimate_minutes": 5},
            {"key": "a1", "title": "Draft", "description": "", "parent": "a", "depends_on": [], "acceptance_criteria": ["ok"], "estimate_minutes": 5}
        ]});
        let r = Router::new(LlmMode::Hybrid, Some(Backend::Mock(MockBackend::new([Ok(plan)]))), None);
        let g = dispatch(&mut s, &r, "add_goal", &json!({"text": "Blog post\nabout Rust"})).await.unwrap();
        assert_eq!(g["goal"]["description"], "about Rust");
        dispatch(&mut s, &r, "plan_goal", &json!({"goal_id": g["goal"]["id"]})).await.unwrap();

        let today = dispatch(&mut s, &r, "today", &json!({})).await.unwrap();
        let t = &today["tasks"][0];
        assert_eq!((t["title"].as_str(), t["goal_title"].as_str(), t["parent_title"].as_str()), (Some("Draft"), Some("Blog post"), Some("Write it")));

        let blocked = dispatch(&mut s, &r, "set_status", &json!({"task_id": t["id"], "status": "blocked"})).await.unwrap();
        assert_eq!(blocked["task"]["status"], "blocked");
        dispatch(&mut s, &r, "set_status", &json!({"task_id": t["id"], "status": "todo"})).await.unwrap();
        let done = dispatch(&mut s, &r, "complete_task", &json!({"task_id": t["id"], "result": "pass"})).await.unwrap();
        assert_eq!(done["goal_closed"], true);
        assert!(dispatch(&mut s, &r, "nope", &json!({})).await.is_err());

        // A task added by hand lands at the end, with its acceptance criteria.
        let p = dispatch(&mut s, &r, "add_goal", &json!({"text": "Launch"})).await.unwrap();
        let pid = p["goal"]["id"].clone();
        let t1 = dispatch(&mut s, &r, "add_task", &json!({"goal_id": pid, "title": " Write the page ", "criteria": ["loads", ""]})).await.unwrap();
        assert_eq!(t1["task"]["title"], "Write the page");
        assert_eq!(t1["task"]["criteria"][0]["text"], "loads");
        assert_eq!(t1["task"]["criteria"].as_array().unwrap().len(), 1);
        let t2 = dispatch(&mut s, &r, "add_task", &json!({"goal_id": pid, "title": "Post it"})).await.unwrap();
        assert!(t2["task"]["position"].as_i64() > t1["task"]["position"].as_i64());
        assert!(dispatch(&mut s, &r, "add_task", &json!({"goal_id": pid, "title": "  "})).await.is_err());
        assert!(dispatch(&mut s, &r, "add_task", &json!({"goal_id": "missing", "title": "x"})).await.is_err());

        // Context to resume a task: replaced as work moves on; the title stays unless given.
        let id = t1["task"]["id"].as_str().unwrap().to_string();
        let ctx = "Draft in docs/page.md. Next: add screenshots.";
        let u = dispatch(&mut s, &r, "update_task", &json!({"task_id": id, "context": ctx})).await.unwrap();
        assert_eq!((u["task"]["description"].as_str(), u["task"]["title"].as_str()), (Some(ctx), Some("Write the page")));
        let u = dispatch(&mut s, &r, "update_task", &json!({"task_id": id, "title": "Write the landing page"})).await.unwrap();
        assert_eq!((u["task"]["description"].as_str(), u["task"]["title"].as_str()), (Some(ctx), Some("Write the landing page")));
        assert!(dispatch(&mut s, &r, "update_task", &json!({"task_id": id, "title": " "})).await.is_err());
        assert!(dispatch(&mut s, &r, "update_task", &json!({"task_id": "missing", "context": "x"})).await.is_err());
        dispatch(&mut s, &r, "complete_task", &json!({"task_id": id, "result": "fail", "notes": "screenshots missing"})).await.unwrap();
        let h = dispatch(&mut s, &r, "task_history", &json!({"task_id": id})).await.unwrap();
        assert_eq!(h["attempts"][0]["notes"], "screenshots missing");
        let archived = dispatch(&mut s, &r, "set_goal_status", &json!({"goal_id": pid, "status": "archived"})).await.unwrap();
        assert_eq!(archived["goal"]["status"], "archived");
        let listed = |v: &Value| v["goals"].as_array().unwrap().iter().any(|g| g["goal"]["id"] == pid);
        assert!(!listed(&dispatch(&mut s, &r, "goals", &json!({"include_done": true})).await.unwrap()));
        assert!(listed(&dispatch(&mut s, &r, "goals", &json!({"include_done": true, "include_archived": true})).await.unwrap()));
        assert!(dispatch(&mut s, &r, "set_goal_status", &json!({"goal_id": pid, "status": "gone"})).await.is_err());
        assert!(dispatch(&mut s, &r, "screenshot", &json!({"path": "/etc/passwd"})).await.is_err());
    }
}

#[cfg(test)]
#[allow(dead_code)]
fn dispatch_is_send(s: &mut Store, r: &Router) {
    fn send<T: Send>(_: T) {}
    send(dispatch(s, r, "status", &Value::Null));
}
