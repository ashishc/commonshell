//! The supervisor: watches each project's worker, sends the next prompt,
//! opens decisions, and tells the person. No model is involved.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::gate::{self, Ctx, Kind, Repo, Verdict};
use crate::prompts;
use crate::store::{Decision, Project, Role, State, Step, Store};

/// How many projects work at once.
const AT_ONCE: usize = 2;
/// Turns without a finished step: then a fresh look, then the person.
const RETHINK: i64 = 5;
const STUCK: i64 = 10;
pub const APPROVAL_SECS: i64 = 3600;
const MAX_GATES: usize = 5;
const HEADLINE: usize = 90;
const QUESTION: usize = 140;
const STEP: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Starting,
    Ready,
    Busy,
    /// A question is on its screen (Commonshell tells the person about those).
    Asking,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub work: Work,
    /// A usage limit ended its last turn: when it resets, if known.
    pub limit: Option<Option<i64>>,
}

pub struct Started {
    pub session: String,
    pub work_dir: String,
    pub branch: String,
}

/// The sessions that do the work. The app's are Commonshell agent sessions.
pub trait Workers: Send + Sync {
    fn look(&self, session: &str) -> Option<Seen>;
    /// A new session for the project, in its worktree (made on the first start).
    fn start(&self, p: &Project) -> Result<Started>;
    /// Start a stopped session again.
    fn wake(&self, session: &str) -> Result<()>;
    fn send(&self, session: &str, text: &str) -> Result<()>;
    fn stop(&self, session: &str);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub project: String,
    /// The decision it opens, if any.
    pub card: Option<String>,
    pub title: String,
    pub body: String,
    pub mac: bool,
    pub phone: bool,
}

pub trait Voice: Send + Sync {
    fn tell(&self, note: Note);
    /// Something on the window changed.
    fn changed(&self);
}

#[derive(Debug, Clone, Copy)]
pub struct Env {
    pub now: i64,
    /// The hour and the day on this Mac's clock.
    pub hour: u32,
    pub day: i64,
    /// The person is using Commonshell on the Mac.
    pub at_mac: bool,
}

impl Env {
    fn quiet(&self) -> bool {
        self.hour >= 22 || self.hour < 8
    }
}

pub struct Assistant {
    store: Mutex<Store>,
    /// What the person approved: fingerprint → (project, until). Only in
    /// memory: a worker can write files, so it must not find these in one.
    approvals: Mutex<HashMap<String, (String, i64)>>,
    last_told: Mutex<i64>,
    pub workers: Box<dyn Workers>,
    pub voice: Box<dyn Voice>,
}

pub fn cut(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max { s } else { format!("{}…", s.chars().take(max - 1).collect::<String>().trim_end()) }
}

fn list<'v>(v: &'v Value, key: &str) -> &'v [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

pub fn decision(p: &Project, kind: &str, question: &str, options: &[&str], now: i64) -> Decision {
    Decision {
        id: String::new(),
        project: p.id.clone(),
        kind: kind.into(),
        question: cut(question, QUESTION),
        why: String::new(),
        detail: String::new(),
        options: options.iter().map(|o| o.to_string()).collect(),
        recommended: 0,
        fingerprint: String::new(),
        subject: String::new(),
        answer: None,
        created_at: now,
        answered_at: None,
        seen_at: None,
        told_at: None,
        phone_at: None,
        reminders: 0,
    }
}

pub struct GateAsk<'a> {
    pub session: &'a str,
    pub kind: Kind,
    pub what: &'a str,
    /// The command or call, word for word.
    pub detail: &'a str,
    pub cwd: &'a str,
    pub fingerprint: &'a str,
}

impl Assistant {
    pub fn new(store: Store, workers: Box<dyn Workers>, voice: Box<dyn Voice>) -> Self {
        Self { store: Mutex::new(store), approvals: Mutex::default(), last_told: Mutex::new(0), workers, voice }
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- gates ----

    /// A worker's gate hook asks about a tool call it may not make on its own.
    /// The rules run again here, so the card says what the call really is,
    /// whoever sent it. `Err` is what the worker is told.
    pub fn gate_call(&self, session: &str, root: &str, call: &Value, home: &str, repo: &dyn Repo, now: i64) -> Result<()> {
        let tool = call["tool_name"].as_str().unwrap_or_default();
        let input = &call["tool_input"];
        let cwd = call["cwd"].as_str().filter(|c| !c.is_empty()).unwrap_or(root);
        let ctx = Ctx { cwd: cwd.into(), roots: vec![root.into()], home: home.into(), repo };
        let (kind, what) = match gate::judge(tool, input, &ctx) {
            Verdict::Allow => return Ok(()),
            Verdict::Rephrase(how) => bail!("{how}"),
            Verdict::Ask(kind, what) => (kind, what),
        };
        let detail = gate::command_of(tool, input).map_or_else(|| format!("{tool} {input}"), String::from);
        let fingerprint = gate::fingerprint(tool, input, &ctx.cwd, repo);
        if self.gate(&GateAsk { session, kind, what: &what, detail: &detail, cwd, fingerprint: &fingerprint }, now)? {
            return Ok(());
        }
        bail!(
            "Needs the person: {what}. They have been asked. Don't try it another way. Go on with other work if there is any; \
             otherwise end the turn with project_report, state blocked. You are told here when they answer."
        )
    }

    /// A worker wants to do something gated. True once, if the person approved
    /// exactly this; otherwise it is on a card, and the answer is no for now.
    pub fn gate(&self, ask: &GateAsk, now: i64) -> Result<bool> {
        let store = self.store();
        let p = store.project_of_session(ask.session)?.context("this session isn't one of CSPA's projects")?;
        {
            let mut ok = self.approvals.lock().unwrap_or_else(|e| e.into_inner());
            ok.retain(|_, (_, until)| *until > now);
            if ok.get(ask.fingerprint).is_some_and(|(project, _)| *project == p.id) {
                ok.remove(ask.fingerprint);
                return Ok(true);
            }
        }
        let open: Vec<Decision> = store.open_decisions()?.into_iter().filter(|d| d.project == p.id && d.kind == "gate").collect();
        if open.iter().any(|d| d.fingerprint == ask.fingerprint) {
            return Ok(false);
        }
        // The same action after a new commit replaces the card it makes stale.
        for d in open.iter().filter(|d| d.subject == ask.what) {
            store.answer(&d.id, "Replaced by a newer one", now)?;
        }
        if open.len() >= MAX_GATES {
            bail!("{MAX_GATES} approvals are already waiting for the person");
        }
        let no = if ask.kind == Kind::Pay { "Don't pay" } else { "No" };
        let mut d = decision(&p, "gate", &format!("{}?", ask.what.trim_end_matches('?')), &["Approve", no], now);
        d.detail = format!("{}\n\nin {}", ask.detail, ask.cwd);
        d.fingerprint = ask.fingerprint.into();
        d.subject = ask.what.into();
        d.why = p.headline.clone();
        store.add_decision(&d)?;
        drop(store);
        self.voice.changed();
        Ok(false)
    }

    /// The person answered a card. Only the window and the paired phone call
    /// this: no model and no worker can.
    pub fn answer(&self, id: &str, answer: &str, env: &Env) -> Result<()> {
        let store = self.store();
        let d = store.decision(id)?;
        let answer = answer.trim();
        if answer.is_empty() {
            bail!("the answer is empty");
        }
        if d.kind != "question" && d.kind != "stuck" && !d.options.iter().any(|o| o == answer) {
            bail!("pick one of the answers on the card");
        }
        store.answer(id, answer, env.now)?;
        let mut p = store.project(&d.project)?;
        let yes = d.options.first().is_some_and(|o| o == answer);
        match d.kind.as_str() {
            "gate" if yes => {
                let until = env.now + APPROVAL_SECS;
                self.approvals.lock().unwrap_or_else(|e| e.into_inner()).insert(d.fingerprint.clone(), (p.id.clone(), until));
                p.tell(&format!(
                    "Approved, once, for the next hour: {}. Run exactly this again, unchanged and before any new commit:\n{}",
                    d.subject, d.detail
                ));
            }
            "gate" => p.tell(&format!("The person said no to: {}. Don't try it again. Go on without it, or report what it blocks.", d.subject)),
            "drop_step" => {
                let mut s = store.step(&d.subject)?;
                if yes {
                    s.state = "skipped".into();
                    store.save_step(&s)?;
                }
                p.tell(&format!("The person's answer on dropping \"{}\": {answer}.", s.title));
            }
            "yours" => {
                let mut s = store.step(&d.subject)?;
                s.state = if yes { "done" } else { "skipped" }.into();
                s.done_at = Some(env.now);
                store.save_step(&s)?;
                p.tell(&format!("The person's step \"{}\": {}.", s.title, if yes { "done" } else { "skipped" }));
            }
            "budget" if yes => {
                p.max_turns = p.turns + 30;
                p.tell("Continue.");
            }
            "budget" => {
                p.state = State::Waiting;
                p.headline = "Continues tomorrow".into();
                p.wake_at = Some(env.now + i64::from(24 - env.hour.min(23)) * 3600);
            }
            "stuck" if answer == "Pause" => p.state = State::Paused,
            "stuck" => {
                p.idle_turns = 0;
                p.fresh = true;
                if !d.detail.is_empty() {
                    p.tell(&d.detail);
                }
                p.tell(if yes { "Try again, with a different approach." } else { answer });
            }
            _ => p.tell(&format!("You asked: {} The person answered: {answer}.", d.question)),
        }
        // Their answer is what it was waiting for, or may be: look now.
        if p.state == State::Waiting && d.kind != "budget" {
            p.state = State::Working;
        }
        store.save(&p, env.now)?;
        drop(store);
        self.voice.changed();
        Ok(())
    }

    // ---- reports ----

    /// `project_report` from a worker. What it returns is told to the worker.
    pub fn report(&self, session: &str, r: &Value, now: i64) -> Result<String> {
        let store = self.store();
        let mut p = store.project_of_session(session)?.context("this session isn't one of CSPA's projects, so it has nothing to report")?;
        let headline = cut(r["headline"].as_str().unwrap_or_default(), HEADLINE);
        if headline.is_empty() {
            bail!("give a headline: what is happening now, in under {HEADLINE} characters");
        }
        let steps = store.steps(&p.id)?;
        let find = |id: &str| steps.iter().find(|s| s.id == id.trim_matches(['[', ']'])).cloned().with_context(|| format!("no step {id}; use the ids in the prompt"));

        if p.role == Role::Check {
            let checks = list(r, "checks");
            if checks.is_empty() {
                bail!("you are checking: give one entry in checks for each step");
            }
            let mut found = Vec::new();
            for c in checks {
                found.push((find(c["step"].as_str().unwrap_or_default())?, c));
            }
            for (mut s, c) in found {
                let proof = cut(c["proof"].as_str().unwrap_or_default(), 200);
                if c["pass"] == true && !proof.is_empty() {
                    s.state = "done".into();
                    s.done_at = s.done_at.or(Some(now));
                    s.reason.clear();
                    s.proof = proof;
                    if let Some(l) = link(&c["link"]) {
                        s.link = l;
                    }
                    p.idle_turns = 0;
                } else {
                    s.state = "todo".into();
                    s.done_at = None;
                    s.reason = if proof.is_empty() { "the check gave no proof".into() } else { proof };
                }
                store.save_step(&s)?;
            }
            p.fresh = true;
            p.after = State::Working;
            p.headline = headline;
            p.reported = true;
            store.save(&p, now)?;
            drop(store);
            self.voice.changed();
            return Ok("Recorded. End your turn now.".into());
        }

        let new = list(r, "steps");
        if p.role == Role::Plan && steps.is_empty() {
            if r["state"] != "needs_decision" && !(1..=9).contains(&new.len()) {
                bail!("give the plan: 3 to 9 steps");
            }
        } else if steps.iter().filter(|s| s.open()).count() + new.len() > 15 {
            bail!("that is too many open steps; keep them to results the person would recognise");
        }
        let finished = list(r, "finished_steps").iter().map(|v| find(v.as_str().unwrap_or_default())).collect::<Result<Vec<_>>>()?;
        let drop_step = r["drop_step"]["step"].as_str().map(find).transpose()?;
        let asks = r["state"] == "needs_decision";
        let question = r["decision"]["question"].as_str().unwrap_or_default();
        if asks && question.trim().is_empty() {
            bail!("needs_decision needs decision.question");
        }

        let evidence = cut(r["evidence"].as_str().unwrap_or_default(), 200);
        for s in new {
            let title = cut(s["title"].as_str().unwrap_or_default(), STEP);
            if title.is_empty() || steps.iter().any(|old| old.title == title) {
                continue;
            }
            let owner = if s["owner"] == "you" { "you" } else { "worker" };
            store.add_step(&p.id, &title, &cut(s["done_means"].as_str().unwrap_or_default(), 300), owner, p.role != Role::Plan)?;
        }
        let mut claims = finished;
        if r["state"] == "done" {
            claims.extend(store.steps(&p.id)?);
        }
        for mut s in claims.into_iter().filter(|s| s.open() && s.owner == "worker") {
            s.state = "check".into();
            s.proof = evidence.clone();
            if let Some(l) = link(&r["link"]) {
                s.link = l;
            }
            store.save_step(&s)?;
        }
        if let Some(s) = drop_step.filter(Step::open)
            && !store.open_decisions()?.iter().any(|d| d.kind == "drop_step" && d.subject == s.id)
        {
            let mut d = decision(&p, "drop_step", &format!("Drop \"{}\"?", s.title), &["Drop it", "Keep it"], now);
            d.why = cut(r["drop_step"]["why"].as_str().unwrap_or_default(), 200);
            d.subject = s.id;
            store.add_decision(&d)?;
        }
        for c in list(r, "changes") {
            let (what, matters) = (cut(c["what"].as_str().unwrap_or_default(), 120), c["matters"].as_str().unwrap_or_default());
            if !what.is_empty() && matches!(matters, "decision" | "plan" | "result") {
                store.add_fact(&p.id, &what, matters, now)?;
            }
        }
        p.after = State::Working;
        match r["state"].as_str() {
            Some("needs_decision") => {
                let mut options: Vec<String> = list(&r["decision"], "options").iter().filter_map(|o| o.as_str()).map(|o| cut(o, 40)).collect();
                options.truncate(3);
                let mut d = decision(&p, "question", question, &[], now);
                d.recommended = (r["decision"]["recommended"].as_u64().unwrap_or(0) as usize).min(options.len().saturating_sub(1));
                d.options = options;
                d.why = cut(r["decision"]["why"].as_str().unwrap_or_default(), 200);
                store.add_decision(&d)?;
                p.after = State::NeedsYou;
            }
            Some("blocked") => match r["wait_minutes"].as_f64().filter(|m| *m > 0.0) {
                Some(m) => {
                    p.after = State::Waiting;
                    p.wake_at = Some(now + (m.min(1440.0) * 60.0) as i64);
                }
                None => {
                    p.after = State::NeedsYou;
                    if !store.open_decisions()?.iter().any(|d| d.project == p.id) && p.say.is_empty() {
                        let mut d = decision(&p, "stuck", &format!("Blocked: {headline}"), &["Try again", "Pause"], now);
                        d.why = evidence;
                        store.add_decision(&d)?;
                    }
                }
            },
            Some("continue" | "done") => {}
            _ => bail!("state is one of continue, needs_decision, blocked, done"),
        }
        p.headline = headline;
        p.next = cut(r["next"].as_str().unwrap_or_default(), 200);
        p.reported = true;
        store.save(&p, now)?;
        drop(store);
        self.voice.changed();
        Ok("Recorded. End your turn now; Commonshell continues the project.".into())
    }

    // ---- the loop ----

    /// One look at every project. Call it every few seconds.
    pub fn tick(&self, env: &Env) {
        let ids: Vec<String> = match self.store().projects() {
            Ok(p) => p.into_iter().map(|p| p.id).collect(),
            Err(e) => return eprintln!("cspa: {e:#}"),
        };
        for id in ids {
            match self.advance(&id, env) {
                Ok(true) => self.voice.changed(),
                Ok(false) => {}
                Err(e) => {
                    eprintln!("cspa: project {id}: {e:#}");
                    self.fail(&id, &format!("{e:#}"), env);
                }
            }
        }
        if let Err(e) = self.tell(env) {
            eprintln!("cspa: notifications: {e:#}");
        }
    }

    /// Something in the app went wrong (a folder is gone, git failed): say so, once.
    fn fail(&self, id: &str, error: &str, env: &Env) {
        let store = self.store();
        let Ok(mut p) = store.project(id) else { return };
        p.state = State::Stalled;
        p.turn_open = false;
        p.headline = cut(error, HEADLINE);
        let mut d = decision(&p, "stuck", &format!("{} can't continue", p.title), &["Try again", "Pause"], env.now);
        // Kept on the card, and passed on when they say to try again.
        d.detail = std::mem::take(&mut p.say);
        d.why = cut(error, 200);
        let _ = store.add_decision(&d).and_then(|_| store.save(&p, env.now));
        drop(store);
        self.voice.changed();
    }

    fn advance(&self, id: &str, env: &Env) -> Result<bool> {
        let store = self.store();
        let Ok(mut p) = store.project(id) else { return Ok(false) };
        let today = env.day.to_string();
        if p.turns_day != today {
            p.turns_day = today;
            p.turns = 0;
            store.save(&p, env.now)?;
        }
        let seen = p.session.as_deref().and_then(|s| self.workers.look(s));
        if p.turn_open {
            return self.watch_turn(&store, p, seen, env);
        }
        match p.state {
            State::Paused | State::Done => return Ok(false),
            State::Waiting if p.wake_at.is_some_and(|t| t > env.now) => return Ok(false),
            State::NeedsYou | State::Stalled if p.say.is_empty() => return Ok(false),
            _ => {}
        }
        p.state = State::Working;
        p.wake_at = None;
        let steps = store.steps(&p.id)?;
        let claimed = steps.iter().any(|s| s.state == "check");
        let open = steps.iter().any(|s| s.open() && s.state != "check" && s.owner == "worker");
        if !claimed && !open && !steps.is_empty() && p.say.is_empty() {
            return self.nothing_left(&store, p, &steps, env);
        }
        if p.turns >= p.max_turns {
            let d = decision(&p, "budget", &format!("{} used its {} turns for today. Keep going?", p.title, p.turns), &["30 more", "Tomorrow"], env.now);
            store.add_decision(&d)?;
            p.state = State::NeedsYou;
            store.save(&p, env.now)?;
            return Ok(true);
        }
        if p.idle_turns >= STUCK {
            let mut d = decision(&p, "stuck", &format!("{}: no step finished in {} turns. Try again?", p.title, p.idle_turns), &["Try again", "Pause"], env.now);
            d.why = p.headline.clone();
            d.detail = std::mem::take(&mut p.say);
            store.add_decision(&d)?;
            p.state = State::NeedsYou;
            store.save(&p, env.now)?;
            return Ok(true);
        }
        // With everything ticked, an instruction from the person goes to a worker, who adds the steps it needs.
        let role = if steps.is_empty() { Role::Plan } else if claimed { Role::Check } else { Role::Work };
        let rethink = p.idle_turns == RETHINK && role == Role::Work;
        let running = store.projects()?.iter().filter(|o| o.turn_open && o.id != p.id).count();
        if running >= AT_ONCE {
            return Ok(false);
        }
        let gone = seen.is_none();
        if p.fresh || gone || role != p.role || (rethink && !p.nudged) {
            if let Some(s) = p.session.take() {
                self.workers.stop(&s);
            }
            let started = self.workers.start(&p)?;
            p.session = Some(started.session);
            p.work_dir = started.work_dir;
            p.branch = started.branch;
            p.role = role;
            p.fresh = false;
            // Marks that the fresh look has its session, so it isn't started again.
            p.nudged = rethink;
            store.save(&p, env.now)?;
            return Ok(true);
        }
        let session = p.session.clone().context("no session")?;
        match seen.map(|s| s.work) {
            Some(Work::Ready) => {}
            Some(Work::Stopped) => {
                self.workers.wake(&session)?;
                return Ok(false);
            }
            _ => return Ok(false),
        }
        if role == Role::Work
            && !steps.iter().any(|s| s.state == "now")
            && let Some(mut s) = steps.iter().find(|s| s.state == "todo" && s.owner == "worker").cloned()
        {
            s.state = "now".into();
            s.started_at = s.started_at.or(Some(env.now));
            store.save_step(&s)?;
        }
        let text = prompts::prompt(&p, role, &steps, &store.answers(&p.id, 10)?, rethink);
        self.workers.send(&session, &text)?;
        if role != Role::Check {
            p.say.clear();
        }
        p.turn_open = true;
        p.reported = false;
        p.nudged = false;
        p.turns += 1;
        p.idle_turns += 1;
        store.save(&p, env.now)?;
        Ok(true)
    }

    fn watch_turn(&self, store: &Store, mut p: Project, seen: Option<Seen>, env: &Env) -> Result<bool> {
        let paused = p.state == State::Paused;
        match seen {
            Some(Seen { work: Work::Starting | Work::Busy | Work::Asking, .. }) => return Ok(false),
            Some(Seen { work: Work::Ready, limit: Some(reset) }) if !p.reported => {
                p.turn_open = false;
                p.turns -= 1;
                p.idle_turns -= 1;
                p.wake_at = Some(reset.filter(|t| *t > env.now).unwrap_or(env.now + 1800));
                p.state = State::Waiting;
                p.headline = "Usage limit reached, continues when it resets".into();
                p.tell("The last turn was cut off by a usage limit. Look at what is already done, then continue.");
            }
            Some(Seen { work: Work::Ready, .. }) if p.reported => {
                p.turn_open = false;
                p.nudged = false;
                p.state = p.after;
            }
            Some(Seen { work: Work::Ready, .. }) if !p.nudged => {
                let s = p.session.clone().context("no session")?;
                self.workers.send(&s, prompts::NUDGE)?;
                p.nudged = true;
                store.save(&p, env.now)?;
                return Ok(false);
            }
            Some(Seen { work: Work::Ready, .. }) => {
                p.turn_open = false;
                p.nudged = false;
                p.state = State::Stalled;
                p.headline = "Stopped without saying where it is".into();
                let d = decision(&p, "stuck", &format!("{} stopped without a report. Try again?", p.title), &["Try again", "Pause"], env.now);
                store.add_decision(&d)?;
            }
            // The session died, or the app was closed in the middle of a turn.
            Some(Seen { work: Work::Stopped, .. }) | None => {
                p.turn_open = false;
                if p.reported {
                    p.state = p.after;
                } else {
                    p.state = State::Waiting;
                    p.wake_at = Some(env.now + 20);
                    p.tell("The last turn was cut off. Look at what is already done, then continue.");
                }
            }
        }
        if paused && p.state != State::Done {
            p.state = State::Paused;
        }
        store.save(&p, env.now)?;
        Ok(true)
    }

    /// Every worker's step is closed: wait for the person's own, or finish.
    fn nothing_left(&self, store: &Store, mut p: Project, steps: &[Step], env: &Env) -> Result<bool> {
        if let Some(s) = steps.iter().find(|s| s.open()) {
            if !store.open_decisions()?.iter().any(|d| d.kind == "yours" && d.subject == s.id) {
                let mut d = decision(&p, "yours", &format!("Yours to do: {}", s.title), &["Done", "Skip"], env.now);
                d.why = s.done_means.clone();
                d.subject = s.id.clone();
                store.add_decision(&d)?;
            }
            p.state = State::NeedsYou;
            p.headline = cut(&format!("Waiting for you: {}", s.title), HEADLINE);
        } else {
            if let Some(s) = p.session.take() {
                self.workers.stop(&s);
            }
            p.state = State::Done;
            p.headline = "Done".into();
            p.next.clear();
            p.tell_done = true;
            store.add_fact(&p.id, &format!("{} is finished", p.title), "result", env.now)?;
        }
        store.save(&p, env.now)?;
        Ok(true)
    }

    // ---- telling the person ----

    fn tell(&self, env: &Env) -> Result<()> {
        if env.quiet() {
            return Ok(());
        }
        let store = self.store();
        let projects = store.projects()?;
        let title = |id: &str| projects.iter().find(|p| p.id == id).map_or("", |p| p.title.as_str()).to_string();
        let mut notes = Vec::new();
        for p in projects.iter().filter(|p| p.tell_done) {
            let mut p = p.clone();
            p.tell_done = false;
            store.save(&p, p.updated_at)?;
            notes.push(Note { project: p.id, card: None, title: p.title, body: "Done. Everything on its list is checked.".into(), mac: !env.at_mac, phone: !env.at_mac });
        }
        let mut last = self.last_told.lock().unwrap_or_else(|e| e.into_inner());
        let (mut fresh, mut phone) = (Vec::new(), Vec::new());
        for mut d in store.open_decisions()? {
            match (d.told_at, d.phone_at) {
                (None, _) if d.seen_at.is_some() => {
                    d.told_at = Some(env.now);
                    store.save_telling(&d)?;
                }
                (None, _) => fresh.push(d),
                // Shown on the Mac, but nobody answered: they may have walked away.
                (Some(t), None) if env.now - t >= 180 => phone.push(d),
                (Some(_), Some(t)) if d.reminders == 0 && env.now - t >= 7200 => phone.push(d),
                // Once more the next morning, then it stays on the list.
                (Some(_), Some(t)) if d.reminders == 1 && env.now - t >= 8 * 3600 => phone.push(d),
                _ => {}
            }
        }
        let due = !fresh.is_empty() && env.now - *last >= 60;
        let batch: Vec<Decision> = if due { fresh } else { Vec::new() }.into_iter().chain(phone).collect();
        if !batch.is_empty() {
            *last = env.now;
            let again = batch.iter().all(|d| d.told_at.is_some());
            let (mac, to_phone) = (!env.at_mac && !again, !env.at_mac || again);
            notes.push(match batch.as_slice() {
                [d] => Note { project: d.project.clone(), card: Some(d.id.clone()), title: title(&d.project), body: d.question.clone(), mac, phone: to_phone },
                many => {
                    let mut names: Vec<String> = many.iter().map(|d| title(&d.project)).collect();
                    names.dedup();
                    Note { project: many[0].project.clone(), card: Some(many[0].id.clone()), title: format!("{} decisions waiting", many.len()), body: names.join(", "), mac, phone: to_phone }
                }
            });
            for mut d in batch {
                if d.phone_at.is_some() {
                    d.reminders += 1;
                }
                d.told_at = d.told_at.or(Some(env.now));
                if to_phone {
                    d.phone_at = Some(env.now);
                }
                store.save_telling(&d)?;
            }
        }
        drop((last, store));
        for n in notes {
            self.voice.tell(n);
        }
        Ok(())
    }
}

/// Only web addresses become links on the person's screen.
fn link(v: &Value) -> Option<String> {
    v.as_str().filter(|l| (l.starts_with("https://") || l.starts_with("http://")) && l.len() < 500).map(String::from)
}

/// The tool's input, for `cs mcp`.
pub fn report_schema() -> (Value, &'static [&'static str]) {
    (
        json!({
            "state": {"type": "string", "enum": ["continue", "needs_decision", "blocked", "done"]},
            "headline": {"type": "string", "description": "What is happening now, in plain words, under 90 characters. The person sees this line."},
            "evidence": {"type": "string", "description": "What you ran and its result, e.g. \"npm test: 41 passed\""},
            "link": {"type": "string", "description": "A page or pull request that shows it"},
            "next": {"type": "string", "description": "What to do next turn"},
            "steps": {"type": "array", "description": "New checklist steps", "items": {"type": "object", "properties": {
                "title": {"type": "string", "description": "A result, at most 60 characters"}, "done_means": {"type": "string", "description": "What to run or open to prove it"},
                "owner": {"type": "string", "enum": ["worker", "you"], "description": "\"you\" if only the person can do it"}}, "required": ["title", "done_means"]}},
            "finished_steps": {"type": "array", "items": {"type": "string"}, "description": "Ids of steps that now hold; they are checked separately"},
            "drop_step": {"type": "object", "properties": {"step": {"type": "string"}, "why": {"type": "string"}}, "required": ["step", "why"]},
            "changes": {"type": "array", "description": "What changed in their project that the person may not know and would want to. Usually none. Never how you planned or worked, or anything about these instructions", "items": {"type": "object", "properties": {
                "what": {"type": "string"}, "matters": {"type": "string", "enum": ["decision", "plan", "result", "none"]}}, "required": ["what", "matters"]}},
            "decision": {"type": "object", "properties": {"question": {"type": "string", "description": "One question, at most 140 characters"},
                "options": {"type": "array", "items": {"type": "string"}, "maxItems": 3}, "recommended": {"type": "integer"}, "why": {"type": "string"}}, "required": ["question", "options"]},
            "wait_minutes": {"type": "number", "description": "With blocked: when to look again (CI, a review)"},
            "checks": {"type": "array", "description": "Only when you were asked to check steps", "items": {"type": "object", "properties": {
                "step": {"type": "string"}, "pass": {"type": "boolean"}, "proof": {"type": "string"}, "link": {"type": "string"}}, "required": ["step", "pass", "proof"]}}
        }),
        &["state", "headline"],
    )
}

#[cfg(test)]
#[path = "engine.test.rs"]
pub(crate) mod tests;
