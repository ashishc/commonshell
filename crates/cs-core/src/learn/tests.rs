use chrono::{Duration, Utc};
use rusqlite::params;
use serde_json::{Value, json};

use super::*;
use crate::config::LlmMode;
use crate::llm::{Backend, MockBackend};
use crate::model::TaskStatus;
use crate::store::GoalContext;

fn router(local: Vec<Result<Value, String>>, claude: Vec<Result<Value, String>>) -> Router {
    Router::new(
        LlmMode::Hybrid,
        Some(Backend::Mock(MockBackend::new(local))),
        Some(Backend::Mock(MockBackend::new(claude))),
    )
}

fn plan(titles: &[&str]) -> Value {
    let tasks: Vec<Value> = titles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            json!({"key": format!("k{i}"), "title": t, "description": "", "parent": "", "depends_on": [],
                   "acceptance_criteria": ["works"], "estimate_minutes": 10})
        })
        .collect();
    json!({"tasks": tasks})
}

fn rule(store: &mut Store, trigger: &str, guidance: &str, scope: Scope, value: &str) -> Pattern {
    learn_rule(store, trigger, guidance, scope, value).unwrap().pattern().clone()
}

fn learned(store: &mut Store, trigger: &str, guidance: &str, confidence: f64) -> Pattern {
    store
        .add_pattern(&NewPattern {
            trigger: trigger.into(),
            guidance: guidance.into(),
            scope: Scope::Global,
            scope_value: String::new(),
            confidence,
            status: PatternStatus::Pending,
            origin: Origin::Learned,
            source_episode_ids: vec![],
        })
        .unwrap()
        .pattern()
        .clone()
}

#[test]
fn near_duplicates_merge_and_rejections_stick() {
    let mut s = Store::open_in_memory().unwrap();
    let a = learned(
        &mut s,
        "writing Flask endpoints",
        "Add a unit test with the Flask test client for every new route",
        0.5,
    );
    let b = s
        .add_pattern(&NewPattern {
            trigger: "writing Flask endpoints".into(),
            guidance: "Add a unit test using the Flask test client for each new route".into(),
            scope: Scope::Global,
            scope_value: String::new(),
            confidence: 0.4,
            status: PatternStatus::Pending,
            origin: Origin::Learned,
            source_episode_ids: vec![7],
        })
        .unwrap();
    let AddOutcome::Merged(m) = b else { panic!("expected merge, got {b:?}") };
    assert_eq!(m.id, a.id);
    assert!((m.confidence - 0.55).abs() < 1e-9);
    assert_eq!(m.source_episode_ids, [7]);

    // Same text, different scope: separate pattern.
    let c = rule(
        &mut s,
        "writing Flask endpoints",
        "Add a unit test with the Flask test client for every new route",
        Scope::Repo,
        "Shop",
    );
    assert_ne!(c.id, a.id);
    assert_eq!(c.scope_value, "shop");

    s.set_pattern_status(&a.id, PatternStatus::Rejected).unwrap();
    let again = learned(
        &mut s,
        "writing Flask endpoints",
        "Add a unit test with the Flask test client for every new route",
        0.6,
    );
    assert_eq!(again.id, a.id);
    assert_eq!(again.status, PatternStatus::Rejected);
    assert_eq!(s.patterns(&[PatternStatus::Pending, PatternStatus::Approved]).unwrap().len(), 1);
}

#[test]
fn user_rule_overrides_learned_wording() {
    let mut s = Store::open_in_memory().unwrap();
    let a = learned(&mut s, "testing the checkout page", "wait for the app to be ready before asserting totals", 0.4);
    let b = rule(
        &mut s,
        "testing the checkout page",
        "wait for the app to be ready before asserting the totals",
        Scope::Global,
        "",
    );
    assert_eq!(b.id, a.id);
    assert_eq!((b.origin, b.status), (Origin::User, PatternStatus::Approved));
    assert_eq!(b.guidance, "wait for the app to be ready before asserting the totals");
}

#[test]
fn search_respects_scope_status_and_relevance() {
    let mut s = Store::open_in_memory().unwrap();
    let site = rule(
        &mut s,
        "testing pages on shop.example.com",
        "wait for #app[data-ready] before asserting",
        Scope::Site,
        "shop.example.com",
    );
    let repo = rule(&mut s, "changing database queries", "run cargo sqlx prepare afterwards", Scope::Repo, "billing");
    let lang =
        rule(&mut s, "adding Python dependencies", "pin exact versions in requirements.txt", Scope::Language, "python");
    let global =
        rule(&mut s, "writing end-to-end tests", "wait for the page to be ready before asserting", Scope::Global, "");

    fn ids(s: &Store, ctx: &MatchContext, q: &str) -> Vec<String> {
        s.search_patterns(q, ctx, 5).unwrap().into_iter().map(|(p, _)| p.id).collect()
    }
    let plain = MatchContext { text: "Write e2e tests for the checkout page".into(), ..Default::default() };
    let r = ids(&s, &plain, &plain.text);
    assert!(r.contains(&global.id) && !r.contains(&site.id) && !r.contains(&repo.id), "{r:?}");

    let on_site =
        MatchContext { text: "Write e2e tests for checkout on shop.example.com".into(), ..Default::default() };
    assert!(ids(&s, &on_site, &on_site.text).contains(&site.id));

    let in_repo = MatchContext {
        text: "Speed up the invoice database queries".into(),
        repo: Some("Billing".into()),
        languages: vec![],
    };
    assert!(ids(&s, &in_repo, &in_repo.text).contains(&repo.id));

    let py = MatchContext { text: "Add the requests library".into(), repo: None, languages: vec!["python".into()] };
    assert!(ids(&s, &py, "adding a Python dependency").contains(&lang.id));

    s.set_pattern_status(&global.id, PatternStatus::Rejected).unwrap();
    assert!(!ids(&s, &plain, &plain.text).contains(&global.id));

    // Unrelated queries return nothing.
    assert!(ids(&s, &plain, "bake sourdough bread at home").is_empty());
}

#[tokio::test]
async fn patterns_flow_into_plans_and_get_scored() {
    let mut s = Store::open_in_memory().unwrap();
    let p = learned(&mut s, "adding a CSV export", "stream rows instead of building the file in memory", 0.5);
    let goal = s.create_goal("Add CSV export to reports", "", &GoalContext::default()).unwrap();
    // Plan (local), then reflections go to Claude first; uneventful passes skip reflection entirely.
    let r = router(vec![Ok(plan(&["Write export endpoint", "Add button"]))], vec![]);
    let result = planner::plan_goal(&mut s, &r, &goal.id, false).await.unwrap();
    assert_eq!(result.patterns_used, [p.id.clone()]);
    assert_eq!(s.goal(&goal.id).unwrap().planned_by.as_deref(), Some("local"));

    let t1 = result.tasks[0].id.clone();
    let c = s.complete_task(&t1, Outcome::Pass, "").unwrap();
    let rep = after_task_result(&mut s, &r, &c, "", true).await.unwrap();
    assert_eq!(rep.reinforced, [p.id.clone()]);
    assert!(rep.changes.is_empty() && rep.reflect_error.is_none());
    assert!(s.episode(rep.episode_id).unwrap().reflected_at.is_some(), "uneventful pass is marked reflected");
    let after = s.pattern(&p.id).unwrap();
    assert!((after.confidence - 0.6).abs() < 1e-9);
    assert_eq!(after.uses, 1);

    // A failure with notes penalises and triggers reflection (Claude mock answers).
    let reflect = json!({"patterns": [{"trigger": "adding a download button", "guidance": "set Content-Disposition: attachment on the response",
                                        "scope": "global", "scope_value": "", "confidence": 0.9}]});
    let r = router(vec![], vec![Ok(reflect)]);
    let t2 = result.tasks[1].id.clone();
    let c = s.complete_task(&t2, Outcome::Fail, "browser opened the CSV instead of downloading it").unwrap();
    let rep =
        after_task_result(&mut s, &r, &c, "browser opened the CSV instead of downloading it", true).await.unwrap();
    assert_eq!(rep.penalized, [p.id.clone()]);
    assert!((s.pattern(&p.id).unwrap().confidence - 0.4).abs() < 1e-9);
    let AddOutcome::Added(new) = &rep.changes[0] else { panic!("{:?}", rep.changes) };
    assert_eq!(new.status, PatternStatus::Pending);
    assert_eq!(new.confidence, 0.7, "learned confidence is capped");
    assert_eq!(new.source_episode_ids, [rep.episode_id]);
    let ep = s.episode(rep.episode_id).unwrap();
    assert!(ep.summary.contains("Result: fail") && ep.summary.contains("browser opened the CSV"));
}

#[tokio::test]
async fn replan_is_an_override() {
    let mut s = Store::open_in_memory().unwrap();
    let p = learned(&mut s, "adding a settings page", "put every setting behind a feature flag", 0.5);
    let goal = s.create_goal("Add a settings page", "", &GoalContext::default()).unwrap();
    let reflect = json!({"patterns": [{"trigger": "planning a settings page", "guidance": "do not add feature flags for settings",
                                        "scope": "repo", "scope_value": "Web", "confidence": 0.8}]});
    let r = router(vec![Ok(plan(&["Flag everything"])), Ok(plan(&["Build the page"]))], vec![Ok(reflect)]);
    planner::plan_goal(&mut s, &r, &goal.id, false).await.unwrap();

    let (result, rep) = replan(&mut s, &r, &goal.id, "no feature flags here", true).await.unwrap();
    assert_eq!(result.tasks.len(), 1);
    assert_eq!(rep.penalized, [p.id.clone()]);
    assert!((s.pattern(&p.id).unwrap().confidence - 0.3).abs() < 1e-9);
    // The local planner is charged one failure for the overridden plan (plus 2 successful plans).
    assert_eq!(s.llm_success("plan", "local", 10).unwrap(), (2, 3));
    let ep = s.episode(rep.episode_id).unwrap();
    assert_eq!(ep.outcome, EpisodeOutcome::Corrected);
    assert!(ep.summary.contains("no feature flags here") && ep.summary.contains("Flag everything"));
    let new = rep.changes[0].pattern();
    assert_eq!((new.scope, new.scope_value.as_str()), (Scope::Repo, "web"));
}

#[tokio::test]
async fn feedback_scores_patterns_and_charges_planner() {
    let mut s = Store::open_in_memory().unwrap();
    let p = learned(&mut s, "planning a blog post", "outline before drafting", 0.5);
    let goal = s.create_goal("Write a blog post", "", &GoalContext::default()).unwrap();
    let r = router(vec![Ok(plan(&["Outline", "Draft"]))], vec![Err("offline".into())]);
    planner::plan_goal(&mut s, &r, &goal.id, false).await.unwrap();

    let up = feedback(&mut s, &r, &goal.id, true, "", true).await.unwrap();
    assert_eq!(up.reinforced, [p.id.clone()]);
    assert!(up.reflect_error.is_none());

    // Thumbs down reflects; with Claude failing and no more local replies, the episode stays queued.
    let down = feedback(&mut s, &r, &goal.id, false, "too many steps", true).await.unwrap();
    assert!(down.reflect_error.is_some());
    assert_eq!(s.llm_success("plan", "local", 10).unwrap(), (1, 2));
    assert_eq!(s.unreflected_episodes().unwrap().len(), 1);

    let r = router(vec![], vec![Ok(json!({"patterns": []}))]);
    let done = reflect_pending(&mut s, &r).await.unwrap();
    assert_eq!(done.len(), 1);
    assert!(done[0].1.as_ref().unwrap().is_empty());
    assert!(s.unreflected_episodes().unwrap().is_empty());
}

#[tokio::test]
async fn invalid_reflection_escalates() {
    let mut s = Store::open_in_memory().unwrap();
    let goal = s.create_goal("G", "", &GoalContext::default()).unwrap();
    let dup = json!({"patterns": [
        {"trigger": "same", "guidance": "a", "scope": "global", "scope_value": "", "confidence": 0.5},
        {"trigger": "Same", "guidance": "b", "scope": "global", "scope_value": "", "confidence": 0.5}]});
    let site_without_value =
        json!({"patterns": [{"trigger": "x", "guidance": "y", "scope": "site", "scope_value": "", "confidence": 0.5}]});
    let good = json!({"patterns": [{"trigger": "checking out on shop.example.com", "guidance": "wait for #app[data-ready]",
                                     "scope": "site", "scope_value": "Shop.Example.com", "confidence": 0.6}]});
    // Claude first (bad), then local (bad) -> error; next call Claude bad, local good.
    let r = router(vec![Ok(site_without_value), Ok(good)], vec![Ok(dup.clone()), Ok(dup)]);
    let rep = feedback(&mut s, &r, &goal.id, false, "x", true).await.unwrap();
    assert!(rep.reflect_error.as_deref().unwrap().contains("same trigger"));
    let done = reflect_pending(&mut s, &r).await.unwrap();
    let changes = done[0].1.as_ref().unwrap();
    assert_eq!(changes[0].pattern().scope_value, "shop.example.com");
}

#[test]
fn triggers_are_normalized() {
    let mut s = Store::open_in_memory().unwrap();
    let p = learned(&mut s, "When deploying on Fridays:", "don't", 0.5);
    assert_eq!(p.trigger, "deploying on Fridays");
    let e = s.edit_pattern(&p.id, Some("If the build is red,"), None, None).unwrap();
    assert_eq!(e.trigger, "the build is red");
}

#[test]
fn decay_and_prune() {
    let mut s = Store::open_in_memory().unwrap();
    let weak = learned(&mut s, "a weak learned habit about tabs", "use tabs", 0.4);
    let strong = learned(&mut s, "a strong learned habit about tests", "write tests first", 0.7);
    let mine = rule(&mut s, "my own rule about commits", "sign commits", Scope::Global, "");
    let five_weeks_ago = Utc::now() - Duration::weeks(5);
    s.conn.execute("UPDATE patterns SET last_decay_at = ?1", params![five_weeks_ago]).unwrap();
    // `strong` was used two weeks ago: decays 2 weeks from then, not 5.
    s.conn
        .execute(
            "UPDATE patterns SET last_used_at = ?2 WHERE id = ?1",
            params![strong.id, Utc::now() - Duration::weeks(2)],
        )
        .unwrap();

    let (decayed, pruned) = s.maintain_patterns(Utc::now()).unwrap();
    assert_eq!((decayed, pruned), (3, 1));
    assert!(s.pattern(&weak.id).is_err(), "0.4 - 5*0.05 = 0.15 < 0.2 is pruned");
    assert!((s.pattern(&strong.id).unwrap().confidence - 0.6).abs() < 1e-9);
    let mine = s.pattern(&mine.id).unwrap();
    assert!((mine.confidence - 0.55).abs() < 1e-9, "approved patterns decay but are kept");

    // Running again right away changes nothing.
    assert_eq!(s.maintain_patterns(Utc::now()).unwrap(), (0, 0));
}

#[test]
fn edit_reembeds_and_approves() {
    let mut s = Store::open_in_memory().unwrap();
    let p = learned(&mut s, "deploying the API", "run migrations first", 0.5);
    let e = s.edit_pattern(&p.id, Some("deploying the billing API"), None, Some((Scope::Repo, "Billing"))).unwrap();
    assert_eq!((e.status, e.scope_value.as_str()), (PatternStatus::Approved, "billing"));
    let ctx = MatchContext { text: String::new(), repo: Some("billing".into()), languages: vec![] };
    let hits = s.search_patterns("deploy the billing API", &ctx, 5).unwrap();
    assert_eq!(hits[0].0.id, p.id);
    s.delete_pattern(&p.id).unwrap();
    assert!(s.search_patterns("deploy the billing API", &ctx, 5).unwrap().is_empty());
}

#[tokio::test]
async fn slow_tasks_are_reflected_on() {
    let mut s = Store::open_in_memory().unwrap();
    let goal = s.create_goal("G", "", &GoalContext::default()).unwrap();
    let r = router(
        vec![Ok(plan(&["Configure CI caching", "Configure CI caching again"]))],
        vec![Ok(json!({"patterns": []}))],
    );
    let tasks = planner::plan_goal(&mut s, &r, &goal.id, false).await.unwrap().tasks;
    // Started 60 min ago against a 10 min estimate.
    for t in &tasks {
        s.set_task_status(&t.id, TaskStatus::InProgress).unwrap();
        s.conn
            .execute(
                "UPDATE tasks SET started_at = ?2 WHERE id = ?1",
                params![t.id, Utc::now() - Duration::minutes(60)],
            )
            .unwrap();
    }
    let c = s.complete_task(&tasks[0].id, Outcome::Pass, "").unwrap();
    let rep = after_task_result(&mut s, &r, &c, "", true).await.unwrap();
    let ep = s.episode(rep.episode_id).unwrap();
    assert!(ep.duration_secs.unwrap() >= 3590);
    assert!(should_reflect(&ep) && ep.reflected_at.is_some());

    // The second, similar task sees the first one's duration.
    let c = s.complete_task(&tasks[1].id, Outcome::Pass, "").unwrap();
    let rep = after_task_result(&mut s, &r, &c, "", false).await.unwrap();
    assert!(s.episode(rep.episode_id).unwrap().summary.contains("similar past tasks took a median of 60 min"));
}
