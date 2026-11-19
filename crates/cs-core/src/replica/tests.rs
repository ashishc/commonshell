use automerge::sync::State;
use chrono::Utc;
use serde_json::json;

use super::*;
use crate::learn::{EpisodeKind, EpisodeOutcome, MatchContext, NewEpisode, PatternStatus, Scope, learn_rule};
use crate::model::{Outcome, TaskStatus};
use crate::store::{GoalContext, NewTask};

struct Device {
    store: Store,
    replica: Replica,
}

fn device() -> Device {
    Device { store: Store::open_in_memory().unwrap(), replica: Replica::in_memory() }
}

/// One sync session, run the way the network layer does: export, exchange
/// messages until neither side has anything to send, import.
fn sync(a: &mut Device, b: &mut Device) {
    a.replica.export(&a.store).unwrap();
    b.replica.export(&b.store).unwrap();
    let (mut sa, mut sb) = (State::new(), State::new());
    for _ in 0..50 {
        let to_b = a.replica.sync_message(&mut sa);
        if let Some(m) = &to_b {
            b.replica.receive_sync_message(&mut sb, m).unwrap();
        }
        let to_a = b.replica.sync_message(&mut sb);
        if let Some(m) = &to_a {
            a.replica.receive_sync_message(&mut sa, m).unwrap();
        }
        if to_b.is_none() && to_a.is_none() {
            a.replica.import(&mut a.store).unwrap();
            b.replica.import(&mut b.store).unwrap();
            return;
        }
    }
    panic!("sync did not converge");
}

fn task(title: &str, key: &str, deps: &[&str]) -> NewTask {
    NewTask {
        key: key.into(),
        parent_key: None,
        title: title.into(),
        description: String::new(),
        depends_on: deps.iter().map(|d| d.to_string()).collect(),
        criteria: vec!["works".into()],
        estimate_minutes: Some(10),
    }
}

fn titles(s: &Store) -> Vec<String> {
    let mut t: Vec<String> = s.goals(true).unwrap().into_iter().map(|g| g.title).collect();
    t.sort();
    t
}

#[test]
fn goals_tasks_and_patterns_replicate_with_vectors() {
    let (mut a, mut b) = (device(), device());
    let g = a.store.create_goal("Ship v1", "", &GoalContext::default()).unwrap();
    a.store.insert_tasks(&g.id, &[task("Write docs", "d", &[]), task("Release", "r", &["d"])]).unwrap();
    let docs = a.store.next_tasks(Some(&g.id), 5).unwrap()[0].clone();
    a.store.complete_task(&docs.id, Outcome::Pass, "done quickly").unwrap();
    learn_rule(&mut a.store, "writing release notes", "List breaking changes first", Scope::Global, "").unwrap();
    b.store.create_goal("Plan trip", "", &GoalContext::default()).unwrap();

    sync(&mut a, &mut b);

    assert_eq!(titles(&a.store), ["Plan trip", "Ship v1"]);
    assert_eq!(titles(&b.store), titles(&a.store));
    let tasks = b.store.tasks_for_goal(&g.id).unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(b.store.task(&docs.id).unwrap().status, TaskStatus::Done);
    assert_eq!(b.store.attempts(&docs.id).unwrap()[0].notes, "done quickly");
    // Dependencies came across: "Release" is the next task, not blocked by "Write docs".
    assert_eq!(b.store.next_tasks(Some(&g.id), 5).unwrap()[0].title, "Release");
    // The pattern's vector was rebuilt, so search works on the other device.
    let hits = b.store.search_patterns("write release notes for 2.0", &MatchContext::default(), 3).unwrap();
    assert_eq!(hits[0].0.guidance, "List breaking changes first");
}

#[test]
fn concurrent_edits_converge_and_deletes_propagate() {
    let (mut a, mut b) = (device(), device());
    let g = a.store.create_goal("Ship v1", "", &GoalContext::default()).unwrap();
    let t = a.store.insert_tasks(&g.id, &[task("Write docs", "d", &[])]).unwrap()[0].clone();
    let p = learn_rule(&mut a.store, "deploying", "Run migrations first", Scope::Global, "").unwrap().pattern().clone();
    let gone =
        learn_rule(&mut a.store, "naming branches", "Use the ticket id", Scope::Global, "").unwrap().pattern().clone();
    sync(&mut a, &mut b);

    // Different fields edited on each side, plus a delete.
    a.store.set_task_status(&t.id, TaskStatus::Blocked).unwrap();
    b.store.edit_pattern(&p.id, None, Some("Run migrations, then smoke test"), None).unwrap();
    b.store.delete_pattern(&gone.id).unwrap();
    sync(&mut a, &mut b);

    for d in [&a, &b] {
        assert_eq!(d.store.task(&t.id).unwrap().status, TaskStatus::Blocked);
        assert_eq!(d.store.pattern(&p.id).unwrap().guidance, "Run migrations, then smoke test");
        assert!(d.store.pattern(&gone.id).is_err());
        let vectors: i64 = d.store.conn.query_row("SELECT count(*) FROM pattern_vec", [], |r| r.get(0)).unwrap();
        assert_eq!(vectors, 1);
    }

    // A third session with no changes moves nothing.
    sync(&mut a, &mut b);
    assert_eq!(a.store.patterns(&[PatternStatus::Approved]).unwrap().len(), 1);
}

#[test]
fn child_of_concurrently_deleted_parent_is_dropped() {
    let (mut a, mut b) = (device(), device());
    let g = a.store.create_goal("Ship v1", "", &GoalContext::default()).unwrap();
    sync(&mut a, &mut b);

    a.store.conn.execute("DELETE FROM goals WHERE id = ?1", [&g.id]).unwrap();
    b.store.insert_tasks(&g.id, &[task("Late task", "l", &[])]).unwrap();
    b.store
        .record_episode(&NewEpisode {
            kind: EpisodeKind::Feedback,
            goal_id: Some(g.id.clone()),
            task_id: None,
            outcome: EpisodeOutcome::Up,
            summary: "nice plan".into(),
            embed_text: "Ship v1".into(),
            details: json!({}),
            duration_secs: None,
            patterns_used: vec![],
        })
        .unwrap();
    sync(&mut a, &mut b);

    for d in [&a, &b] {
        assert!(d.store.goals(true).unwrap().is_empty());
        let tasks: i64 = d.store.conn.query_row("SELECT count(*) FROM tasks", [], |r| r.get(0)).unwrap();
        assert_eq!(tasks, 0);
        // The episode survives with its goal reference cleared, and is indexed.
        let eps = d.store.episodes(10).unwrap();
        assert_eq!((eps.len(), eps[0].goal_id.as_deref()), (1, None));
        let vectors: i64 = d.store.conn.query_row("SELECT count(*) FROM episode_vec", [], |r| r.get(0)).unwrap();
        assert_eq!(vectors, 1);
    }
}

#[test]
fn devices_and_revocation_replicate() {
    let (mut a, mut b) = (device(), device());
    a.replica.add_device("aaa", "Laptop", Utc::now()).unwrap();
    a.replica.add_device("bbb", "Phone", Utc::now()).unwrap();
    sync(&mut a, &mut b);
    assert!(b.replica.is_trusted("bbb").unwrap());
    assert!(!b.replica.is_trusted("zzz").unwrap());

    a.replica.revoke_device("bbb", Utc::now()).unwrap();
    sync(&mut a, &mut b);
    assert!(!b.replica.is_trusted("bbb").unwrap());
    assert!(b.replica.add_device("bbb", "Phone", Utc::now()).is_err());
    assert_eq!(b.replica.devices().unwrap().len(), 2);

    // Pairing again with a fresh code readmits it, on every device.
    a.replica.readmit_device("bbb").unwrap();
    a.replica.add_device("bbb", "Phone", Utc::now()).unwrap();
    sync(&mut a, &mut b);
    assert!(b.replica.is_trusted("bbb").unwrap());
}

#[test]
fn saved_document_reloads() {
    let dir = std::env::temp_dir().join(format!("cs-replica-{}", crate::model::new_id()));
    let path = dir.join("replica.automerge");
    let mut store = Store::open_in_memory().unwrap();
    store.create_goal("Ship v1", "", &GoalContext::default()).unwrap();
    let mut r = Replica::open(&path).unwrap();
    r.export(&store).unwrap();
    r.save().unwrap();

    let mut fresh = Store::open_in_memory().unwrap();
    let stats = Replica::open(&path).unwrap().import(&mut fresh).unwrap();
    assert_eq!(stats.upserted, 1);
    assert_eq!(titles(&fresh), ["Ship v1"]);
    std::fs::remove_dir_all(dir).unwrap();
}
