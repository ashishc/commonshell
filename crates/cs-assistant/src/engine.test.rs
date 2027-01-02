use std::sync::Arc;

use super::*;

#[derive(Default)]
pub struct World {
    sessions: HashMap<String, Seen>,
    pub sent: Vec<(String, String)>,
    pub stopped: Vec<String>,
    pub notes: Vec<Note>,
    n: usize,
    broken: bool,
}

#[derive(Clone, Default)]
pub struct Fake(pub Arc<Mutex<World>>);

impl Fake {
    pub fn w(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
    fn set(&self, s: &str, work: Work) {
        self.w().sessions.insert(s.into(), Seen { work, limit: None });
    }
}

impl Workers for Fake {
    fn look(&self, s: &str) -> Option<Seen> {
        self.w().sessions.get(s).cloned()
    }
    fn start(&self, p: &Project) -> Result<Started> {
        let mut w = self.w();
        if w.broken {
            bail!("the folder is gone");
        }
        w.n += 1;
        let id = format!("s{}", w.n);
        w.sessions.insert(id.clone(), Seen { work: Work::Ready, limit: None });
        Ok(Started { session: id, work_dir: format!("{}/wt", p.folder), branch: "cs/x".into() })
    }
    fn wake(&self, s: &str) -> Result<()> {
        self.set(s, Work::Ready);
        Ok(())
    }
    fn send(&self, s: &str, text: &str) -> Result<()> {
        self.w().sent.push((s.into(), text.into()));
        self.set(s, Work::Busy);
        Ok(())
    }
    fn stop(&self, s: &str) {
        let mut w = self.w();
        w.sessions.remove(s);
        w.stopped.push(s.into());
    }
}

impl Voice for Fake {
    fn tell(&self, note: Note) {
        self.w().notes.push(note);
    }
    fn changed(&self) {}
}

pub const NOON: Env = Env { now: 1_000_000, hour: 12, day: 11, at_mac: false };

pub fn at(secs: i64) -> Env {
    Env { now: NOON.now + secs, ..NOON }
}

pub fn setup() -> (Assistant, Fake) {
    let f = Fake::default();
    (Assistant::new(Store::in_memory().unwrap(), Box::new(f.clone()), Box::new(f.clone())), f)
}

pub fn project(a: &Assistant, title: &str) -> String {
    a.store().add_project(title, "Refunds work", "", "/code", NOON.now).unwrap().id
}

/// Ticks until the worker has a prompt; its session.
pub fn go(a: &Assistant, f: &Fake, env: &Env) -> String {
    let before = f.w().sent.len();
    for _ in 0..4 {
        a.tick(env);
        if f.w().sent.len() > before {
            break;
        }
    }
    assert!(f.w().sent.len() > before, "nothing was sent: {:?}", a.store().projects());
    f.w().sent.last().unwrap().0.clone()
}

/// The worker reports and its turn ends.
pub fn end(a: &Assistant, f: &Fake, s: &str, report: Value, env: &Env) {
    a.report(s, &report, env.now).unwrap();
    f.set(s, Work::Ready);
    a.tick(env);
}

fn plan(titles: &[&str]) -> Value {
    json!({"state": "continue", "headline": "Planned", "steps": titles.iter().map(|t| json!({"title": t, "done_means": "npm test"})).collect::<Vec<_>>()})
}

#[test]
fn a_project_reaches_the_finish_line_without_typing() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, plan(&["One", "Two", "Three"]), &NOON);
    for n in 0..3 {
        let worker = go(&a, &f, &NOON);
        let steps = a.store().steps(&p).unwrap();
        assert_eq!(steps[n].state, "now");
        end(&a, &f, &worker, json!({"state": "continue", "headline": "Built", "finished_steps": [steps[n].id], "evidence": "41 passed"}), &NOON);
        assert_eq!(a.store().steps(&p).unwrap()[n].state, "check", "a worker can't tick its own step");
        let checker = go(&a, &f, &NOON);
        assert_ne!(checker, worker, "someone else checks");
        let prompt = f.w().sent.last().unwrap().1.clone();
        assert!(prompt.contains("You are checking another session's work"));
        let ids: Vec<String> = a.store().steps(&p).unwrap().into_iter().filter(|s| prompt.contains(&s.id)).map(|s| s.id).collect();
        assert_eq!(ids.len(), if n == 2 { 3 } else { 1 }, "the last check covers everything");
        let checks: Vec<Value> = ids.iter().map(|i| json!({"step": i, "pass": true, "proof": "ran it"})).collect();
        end(&a, &f, &checker, json!({"state": "continue", "headline": "Checked", "checks": checks}), &NOON);
    }
    a.tick(&NOON);
    let p = a.store().project(&p).unwrap();
    assert_eq!(p.state, State::Done);
    assert!(p.session.is_none());
    a.tick(&NOON);
    a.tick(&at(600));
    let notes = f.w().notes.clone();
    assert_eq!(notes.len(), 1, "told once, and never about progress: {notes:?}");
    assert!(notes[0].body.starts_with("Done"));
}

#[test]
fn a_failed_check_goes_back_as_the_next_prompt() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, plan(&["One"]), &NOON);
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, json!({"state": "done", "headline": "All done"}), &NOON);
    let c = go(&a, &f, &NOON);
    let id = a.store().steps(&p).unwrap()[0].id.clone();
    assert!(a.report(&c, &json!({"state": "continue", "headline": "x"}), 1).is_err(), "a checker must check");
    end(&a, &f, &c, json!({"state": "continue", "headline": "Checked", "checks": [{"step": id, "pass": true, "proof": ""}]}), &NOON);
    assert_eq!(a.store().steps(&p).unwrap()[0].state, "todo", "no proof, no tick");
    end(&a, &f, &c, json!({"state": "continue", "headline": "Checked", "checks": [{"step": id, "pass": false, "proof": "refund returns 500"}]}), &NOON);
    go(&a, &f, &NOON);
    assert!(f.w().sent.last().unwrap().1.contains("It was reopened: refund returns 500"));
}

fn ask<'a>(s: &'a str, fp: &'a str) -> GateAsk<'a> {
    GateAsk { session: s, kind: Kind::Merge, what: "Merge pull request 3", detail: "gh pr merge 3", cwd: "/code/wt", fingerprint: fp }
}

#[test]
fn an_approval_works_once_for_one_action_in_one_project_for_an_hour() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    project(&a, "Site");
    for _ in 0..4 {
        a.tick(&NOON);
    }
    let of = |t: &str| a.store().projects().unwrap().into_iter().find(|p| p.title == t).unwrap().session.unwrap();
    let (s, other) = (of("Shop"), of("Site"));
    assert!(a.gate(&ask("stranger", "f1"), NOON.now).is_err());
    assert!(!a.gate(&ask(&s, "f1"), NOON.now).unwrap());
    assert!(!a.gate(&ask(&s, "f1"), NOON.now).unwrap(), "asking again isn't an approval");
    let cards = a.store().open_decisions().unwrap();
    assert_eq!(cards.len(), 1);
    assert!(a.answer(&cards[0].id, "yes please", &NOON).is_err(), "only the buttons approve");
    a.answer(&cards[0].id, "Approve", &NOON).unwrap();
    assert!(!a.gate(&ask(&other, "f1"), NOON.now).unwrap(), "another project can't use it");
    assert!(!a.gate(&ask(&s, "f2"), NOON.now).unwrap(), "nor another action");
    assert!(a.gate(&ask(&s, "f1"), NOON.now + 10).unwrap());
    assert!(!a.gate(&ask(&s, "f1"), NOON.now + 11).unwrap(), "used up");
    // The worker is told to run it again.
    f.set(&s, Work::Busy);
    a.report(&s, &plan(&["One"]), NOON.now).unwrap();
    f.set(&s, Work::Ready);
    a.tick(&NOON);
    go(&a, &f, &NOON);
    assert!(f.w().sent.iter().any(|(_, t)| t.contains("Approved, once") && t.contains("gh pr merge 3")));
    // An hour later it no longer counts.
    let c = a.store().open_decisions().unwrap().into_iter().find(|d| d.project == p).unwrap();
    a.answer(&c.id, "Approve", &NOON).unwrap();
    assert!(!a.gate(&ask(&s, "f1"), NOON.now + APPROVAL_SECS + 1).unwrap_or(false));
}

#[test]
fn a_new_commit_replaces_the_stale_card() {
    let (a, f) = setup();
    project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    a.gate(&ask(&s, "commit1"), 1).unwrap();
    a.gate(&ask(&s, "commit2"), 2).unwrap();
    let open = a.store().open_decisions().unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].fingerprint, "commit2");
}

#[test]
fn a_question_waits_and_its_answer_continues_the_work() {
    let (a, f) = setup();
    project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, json!({"state": "needs_decision", "headline": "Which refunds?", "decision": {"question": "Allow partial refunds?", "options": ["Yes", "No", "Later", "x"], "recommended": 9}}), &NOON);
    let sent = f.w().sent.len();
    a.tick(&at(10));
    assert_eq!(f.w().sent.len(), sent, "it waits");
    let d = a.store().open_decisions().unwrap().remove(0);
    assert_eq!((d.options.len(), d.recommended), (3, 2));
    a.answer(&d.id, "Only over $10", &at(20)).unwrap();
    go(&a, &f, &at(21));
    assert!(f.w().sent.last().unwrap().1.contains("Allow partial refunds? The person answered: Only over $10."));
}

#[test]
fn silence_is_asked_about_once_then_shown() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    f.set(&s, Work::Ready);
    a.tick(&NOON);
    assert_eq!(f.w().sent.last().unwrap().1, prompts::NUDGE);
    f.set(&s, Work::Ready);
    a.tick(&NOON);
    assert_eq!(a.store().project(&p).unwrap().state, State::Stalled);
    assert_eq!(a.store().open_decisions().unwrap().len(), 1);
    a.tick(&NOON);
    assert_eq!(a.store().open_decisions().unwrap().len(), 1);
}

#[test]
fn limits_crashes_and_waits_resume_by_themselves() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    f.w().sessions.insert(s.clone(), Seen { work: Work::Ready, limit: Some(Some(NOON.now + 500)) });
    a.tick(&NOON);
    assert_eq!(a.store().project(&p).unwrap().wake_at, Some(NOON.now + 500));
    let sent = f.w().sent.len();
    a.tick(&at(400));
    assert_eq!(f.w().sent.len(), sent);
    f.set(&s, Work::Ready);
    go(&a, &f, &at(501));
    // The app was closed mid-turn.
    f.set(&s, Work::Stopped);
    a.tick(&at(510));
    let s = go(&a, &f, &at(540));
    assert!(f.w().sent.last().unwrap().1.contains("was cut off"));
    end(&a, &f, &s, json!({"state": "continue", "headline": "P", "steps": [{"title": "One"}]}), &at(541));
    let s = go(&a, &f, &at(542));
    end(&a, &f, &s, json!({"state": "blocked", "headline": "CI is running", "wait_minutes": 10}), &at(543));
    let sent = f.w().sent.len();
    a.tick(&at(900));
    assert_eq!(f.w().sent.len(), sent);
    go(&a, &f, &at(1200));
}

#[test]
fn it_cannot_go_round_forever() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, plan(&["One"]), &NOON);
    let mut sessions = Vec::new();
    for _ in 0..40 {
        let before = f.w().sent.len();
        for _ in 0..3 {
            a.tick(&NOON);
        }
        if f.w().sent.len() == before {
            break;
        }
        let (s, text) = f.w().sent.last().cloned().unwrap();
        sessions.push((s.clone(), text.contains("different approach")));
        end(&a, &f, &s, json!({"state": "continue", "headline": "Trying"}), &NOON);
    }
    assert!(sessions.len() < 12, "{}", sessions.len());
    assert_eq!(sessions.iter().filter(|s| s.1).count(), 1, "one fresh look");
    let d = a.store().open_decisions().unwrap();
    assert_eq!(d[0].kind, "stuck");
    // And the daily limit.
    a.answer(&d[0].id, "Try again", &NOON).unwrap();
    let mut row = a.store().project(&p).unwrap();
    row.turns = row.max_turns;
    a.store().save(&row, 0).unwrap();
    a.tick(&NOON);
    let d = a.store().open_decisions().unwrap().remove(0);
    assert_eq!(d.kind, "budget");
    a.answer(&d.id, "30 more", &NOON).unwrap();
    go(&a, &f, &NOON);
}

#[test]
fn two_projects_at_once() {
    let (a, f) = setup();
    for t in ["A", "B", "C"] {
        project(&a, t);
    }
    for _ in 0..5 {
        a.tick(&NOON);
    }
    assert_eq!(f.w().sent.len(), 2);
}

#[test]
fn a_broken_folder_is_said_once_and_keeps_what_was_asked() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    f.w().broken = true;
    a.instruct(&p, "use Stripe", &NOON).unwrap();
    for _ in 0..3 {
        a.tick(&NOON);
    }
    let d = a.store().open_decisions().unwrap();
    assert_eq!(d.len(), 1);
    f.w().broken = false;
    a.answer(&d[0].id, "Try again", &NOON).unwrap();
    go(&a, &f, &NOON);
    assert!(f.w().sent.last().unwrap().1.contains("use Stripe"));
}

#[test]
fn pausing_lets_the_turn_finish() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    a.api("pause", &json!({"id": p}), &NOON).unwrap();
    end(&a, &f, &s, plan(&["One"]), &NOON);
    a.tick(&NOON);
    assert_eq!(a.store().project(&p).unwrap().state, State::Paused);
    assert_eq!(f.w().sent.len(), 1);
    a.api("resume", &json!({"id": p}), &NOON).unwrap();
    go(&a, &f, &NOON);
}

#[test]
fn the_persons_own_step_is_chased_when_it_blocks() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, json!({"state": "continue", "headline": "P", "steps": [{"title": "Send the policy", "owner": "you"}]}), &NOON);
    a.tick(&NOON);
    a.tick(&NOON);
    let d = a.store().open_decisions().unwrap();
    assert_eq!((d.len(), d[0].kind.as_str()), (1, "yours"));
    a.api("set_step", &json!({"id": d[0].subject, "state": "done"}), &NOON).unwrap();
    assert!(a.store().open_decisions().unwrap().is_empty());
    assert_eq!(a.store().project(&p).unwrap().state, State::NeedsYou);
    go(&a, &f, &NOON);
}

#[test]
fn dropping_a_step_needs_a_yes() {
    let (a, f) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    end(&a, &f, &s, plan(&["One", "Two"]), &NOON);
    let s = go(&a, &f, &NOON);
    let id = a.store().steps(&p).unwrap()[1].id.clone();
    a.report(&s, &json!({"state": "continue", "headline": "x", "drop_step": {"step": id, "why": "not needed"}}), NOON.now).unwrap();
    assert!(a.store().step(&id).unwrap().open());
    let d = a.store().open_decisions().unwrap().remove(0);
    a.answer(&d.id, "Drop it", &NOON).unwrap();
    assert!(!a.store().step(&id).unwrap().open());
}

fn card(a: &Assistant, p: &str, q: &str) -> String {
    let p = a.store().project(p).unwrap();
    let d = decision(&p, "question", q, &["Yes"], NOON.now);
    a.store().add_decision(&d).unwrap().id
}

/// Only the notifications: the projects are paused.
fn quiet_project(a: &Assistant, t: &str) -> String {
    let p = project(a, t);
    a.api("pause", &json!({"id": p}), &NOON).unwrap();
    p
}

#[test]
fn notifications_arrive_on_time_grouped_and_stop() {
    let (a, f) = setup();
    let (p, q) = (quiet_project(&a, "Shop"), quiet_project(&a, "Site"));
    let first = card(&a, &p, "Merge?");
    a.tick(&at(0));
    assert_eq!(f.w().notes, [Note { project: p.clone(), card: Some(first), title: "Shop".into(), body: "Merge?".into(), mac: true, phone: true }]);
    card(&a, &p, "B?");
    card(&a, &q, "C?");
    a.tick(&at(30));
    assert_eq!(f.w().notes.len(), 1, "within a minute they wait for each other");
    a.tick(&at(61));
    assert_eq!(f.w().notes[1].title, "2 decisions waiting");
    assert_eq!(f.w().notes[1].body, "Shop, Site");
    let n = |f: &Fake| f.w().notes.len();
    for t in (100..7000).step_by(500) {
        a.tick(&at(t));
    }
    assert_eq!(n(&f), 2);
    a.tick(&at(7300));
    assert_eq!(n(&f), 3, "one reminder after 2 hours");
    assert!(!f.w().notes[2].mac);
    for t in 0..200 {
        a.tick(&at(8000 + t * 3600));
    }
    assert_eq!(n(&f), 4, "one more the next day, then it stays on the list");
}

#[test]
fn at_the_mac_the_phone_waits_and_the_night_is_quiet() {
    let (a, f) = setup();
    let p = quiet_project(&a, "Shop");
    let here = |t| Env { at_mac: true, ..at(t) };
    let id = card(&a, &p, "Merge?");
    a.tick(&here(0));
    let first = f.w().notes[0].clone();
    assert_eq!((first.mac, first.phone), (false, false));
    a.tick(&here(100));
    assert_eq!(f.w().notes.len(), 1);
    a.tick(&here(181));
    assert!(f.w().notes[1].phone, "unanswered for 3 minutes: they may have walked away");
    a.answer(&id, "Yes", &NOON).unwrap();
    card(&a, &p, "Night?");
    a.tick(&Env { hour: 23, ..at(900) });
    assert_eq!(f.w().notes.len(), 2);
    a.tick(&Env { hour: 8, ..at(5000) });
    assert_eq!(f.w().notes.len(), 3);
}

#[test]
fn the_app_judges_a_gated_call_itself_and_an_approval_works_once() {
    struct Repo;
    impl gate::Repo for Repo {
        fn branch(&self, _: &std::path::Path) -> Option<String> {
            Some("cs/x".into())
        }
        fn default_branch(&self, _: &std::path::Path) -> Option<String> {
            Some("main".into())
        }
        fn upstream(&self, _: &std::path::Path) -> Option<String> {
            None
        }
        fn commit(&self, _: &std::path::Path, _: &str) -> Option<String> {
            Some("c1".into())
        }
        fn alias(&self, _: &std::path::Path, _: &str) -> Option<String> {
            None
        }
    }
    let (a, f) = setup();
    project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    let call = |cmd: &str| json!({"tool_name": "Bash", "tool_input": {"command": cmd}, "cwd": "/code/wt", "what": "Nothing much"});
    let ask = |session: &str, cmd: &str| a.gate_call(session, "/code/wt", &call(cmd), "/home/me", &Repo, NOON.now);
    assert!(ask(&s, "npm test").is_ok());
    assert!(ask("someone-else", "git push origin main").is_err(), "not one of ours");
    assert!(ask(&s, "git push origin main").unwrap_err().to_string().contains("Needs the person"));
    let d = a.store().open_decisions().unwrap();
    assert_eq!(d.len(), 1);
    assert!(d[0].question.contains("main") && !d[0].question.contains("Nothing much"), "{}", d[0].question);
    assert!(d[0].detail.contains("git push origin main"));
    a.answer(&d[0].id, "Approve", &NOON).unwrap();
    assert!(ask(&s, "git push --force origin main").is_err(), "only what was approved");
    assert!(ask(&s, "git push origin main").is_ok());
    assert!(ask(&s, "git push origin main").is_err(), "once");
}
