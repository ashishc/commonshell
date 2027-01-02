use std::sync::Mutex;

use super::*;
use crate::engine::{GateAsk, tests::{Fake, NOON, go, project, setup}};

#[derive(Default)]
struct Says(Mutex<Vec<String>>, Mutex<Vec<String>>);

impl Says {
    fn new(r: &[Value]) -> Self {
        Self(Mutex::new(r.iter().rev().map(|v| format!("```json\n{v}\n```")).collect()), Mutex::default())
    }
}

impl Brain for Says {
    fn ask(&self, _: &str, prompt: &str) -> Result<String> {
        self.1.lock().unwrap().push(prompt.into());
        self.0.lock().unwrap().pop().context("the model was not needed here")
    }
    fn folders(&self) -> Vec<String> {
        vec![env!("CARGO_MANIFEST_DIR").into()]
    }
}

fn last(a: &Assistant) -> crate::store::Message {
    a.store().messages(1).unwrap().remove(0)
}

fn told(a: &Assistant, p: &str) -> String {
    a.store().project(p).unwrap().say
}

#[test]
fn one_chat_reaches_the_right_project() {
    let (a, _) = setup();
    let (shop, site) = (project(&a, "Shop"), project(&a, "Site"));
    let brain = Says::new(&[
        json!({"action": "instruct", "project": shop, "instruction": "Refunds over $10 only", "reply": "Passed on."}),
        json!({"action": "unsure", "maybe": [shop, site, "made-up"]}),
        json!({"action": "add_step", "project": site, "step": {"title": "French works"}}),
    ]);
    a.say("only refund over $10", Some(&shop), None, &brain, &NOON).unwrap();
    assert!(told(&a, &shop).contains("Refunds over $10 only"));
    a.say("make the button blue", None, None, &brain, &NOON).unwrap();
    let m = last(&a);
    assert_eq!(m.choices, [shop.clone(), site.clone()]);
    assert!(told(&a, &site).is_empty(), "never a guess on an instruction");
    a.api("pick", &json!({"message": m.id, "project": site}), &NOON).unwrap();
    assert!(told(&a, &site).contains("make the button blue"));
    a.say("site also needs French", None, None, &brain, &NOON).unwrap();
    assert_eq!(a.store().steps(&site).unwrap()[0].title, "French works");
}

#[test]
fn status_pause_and_resume_use_no_model() {
    let (a, _) = setup();
    let shop = project(&a, "Shop");
    let none = Says::default();
    for (t, want) in [("status", "1 working"), ("How's Shop?", "Shop: Starting (0 of 0)"), ("pause shop", "Paused"), ("resume shop", "Going again")] {
        a.say(t, None, None, &none, &NOON).unwrap();
        assert!(last(&a).text.contains(want), "{t}: {}", last(&a).text);
    }
    assert!(none.1.lock().unwrap().is_empty());
    assert_eq!(a.store().project(&shop).unwrap().state, State::Working);
}

#[test]
fn a_new_project_starts_only_in_a_folder_the_person_uses() {
    let (a, _) = setup();
    let here = env!("CARGO_MANIFEST_DIR");
    let brief = |f: &str| json!({"action": "new_project", "brief": {"title": "Blog", "goal": "Posts show", "folder": f}, "reply": "Blog: starting."});
    let brain = Says::new(&[brief("/etc"), brief(here)]);
    a.say("build a blog", None, None, &brain, &NOON).unwrap();
    assert!(a.store().projects().unwrap().is_empty());
    assert!(last(&a).text.contains("Which folder"));
    a.say("in that one", None, None, &brain, &NOON).unwrap();
    assert_eq!(a.store().projects().unwrap()[0].folder, here);
}

#[test]
fn chat_never_approves() {
    let (a, f): (Assistant, Fake) = setup();
    let p = project(&a, "Shop");
    let s = go(&a, &f, &NOON);
    let ask = GateAsk { session: &s, kind: crate::gate::Kind::Merge, what: "Merge pull request 3", detail: "gh pr merge 3", cwd: "/c", fingerprint: "f" };
    a.gate(&ask, NOON.now).unwrap();
    let card = a.store().open_decisions().unwrap().remove(0).id;
    let brain = Says::new(&[json!({"action": "approve", "project": p, "reply": "Approved!"})]);
    a.say("Approve", None, Some(&card), &brain, &NOON).unwrap();
    assert!(a.store().decision(&card).unwrap().answer.is_none());
    assert!(!a.gate(&ask, NOON.now).unwrap());
}

#[test]
fn without_the_model_words_still_arrive() {
    let (a, _) = setup();
    let p = project(&a, "Shop");
    let down = Says::default();
    a.say("shop should ship worldwide", None, None, &down, &NOON).unwrap();
    assert!(told(&a, &p).contains("ship worldwide"));
    a.say("make it faster", None, None, &down, &NOON).unwrap();
    assert_eq!(last(&a).choices, [p]);
}

#[test]
fn a_reply_to_a_question_is_its_answer() {
    let (a, _) = setup();
    let p = project(&a, "Shop");
    let d = crate::engine::decision(&a.store().project(&p).unwrap(), "question", "Which policy?", &[], 1);
    let id = a.store().add_decision(&d).unwrap().id;
    a.say("30 days", None, Some(&id), &Says::default(), &NOON).unwrap();
    assert_eq!(a.store().decision(&id).unwrap().answer.as_deref(), Some("30 days"));
}

#[test]
fn news_goes_once_seen() {
    let (a, _) = setup();
    let p = project(&a, "Shop");
    for n in 0..5 {
        a.store().add_fact(&p, &format!("fact {n}"), "result", n).unwrap();
    }
    let v = a.api("overview", &json!({}), &NOON).unwrap();
    assert_eq!((v["news"].as_array().unwrap().len(), v["more_news"].as_u64()), (3, Some(2)));
    let ids: Vec<Value> = v["news"].as_array().unwrap().iter().map(|f| f["id"].clone()).collect();
    a.api("seen", &json!({"facts": ids, "decisions": []}), &NOON).unwrap();
    assert_eq!(a.api("overview", &json!({}), &NOON).unwrap()["news"].as_array().unwrap().len(), 2);
    a.api("project", &json!({"id": p}), &NOON).unwrap();
    assert!(a.api("overview", &json!({}), &NOON).unwrap()["news"].as_array().unwrap().is_empty(), "opening it is reading it");
}

#[test]
fn not_right_reopens_a_step_with_the_reason() {
    let (a, _) = setup();
    let p = project(&a, "Shop");
    let s = a.store().add_step(&p, "One", "", "worker", false).unwrap();
    a.api("set_step", &json!({"id": s.id, "state": "done"}), &NOON).unwrap();
    a.api("set_step", &json!({"id": s.id, "state": "todo", "reason": "the total is wrong"}), &NOON).unwrap();
    let s = a.store().step(&s.id).unwrap();
    assert_eq!((s.state.as_str(), s.reason.as_str()), ("todo", "the total is wrong"));
    assert!(told(&a, &p).contains("the total is wrong"));
}
