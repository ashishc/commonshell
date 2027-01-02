//! CSPA's own records: projects, their checklists, decisions, what changed and
//! what the person knows, and the chat. In `assistant.db` in the data folder,
//! on this Mac only. It is a file of its own so that other `cs` builds sharing
//! `commonshell.db` aren't affected.

use std::path::Path;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

const SCHEMA_VERSION: i64 = 1;
const SCHEMA_V1: &str = r#"
CREATE TABLE projects (
    id TEXT PRIMARY KEY, title TEXT NOT NULL, goal TEXT NOT NULL, limits TEXT NOT NULL DEFAULT '',
    folder TEXT NOT NULL, work_dir TEXT NOT NULL DEFAULT '', branch TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL, headline TEXT NOT NULL DEFAULT '', next TEXT NOT NULL DEFAULT '',
    session TEXT, role TEXT NOT NULL DEFAULT 'plan', turn_open INTEGER NOT NULL DEFAULT 0,
    reported INTEGER NOT NULL DEFAULT 0, nudged INTEGER NOT NULL DEFAULT 0,
    say TEXT NOT NULL DEFAULT '', fresh INTEGER NOT NULL DEFAULT 1,
    turns_day TEXT NOT NULL DEFAULT '', turns INTEGER NOT NULL DEFAULT 0, max_turns INTEGER NOT NULL DEFAULT 60,
    idle_turns INTEGER NOT NULL DEFAULT 0, wake_at INTEGER, after TEXT NOT NULL DEFAULT 'working', tell_done INTEGER NOT NULL DEFAULT 0,
    knew INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE TABLE steps (
    id TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, title TEXT NOT NULL, done_means TEXT NOT NULL DEFAULT '',
    owner TEXT NOT NULL DEFAULT 'worker', state TEXT NOT NULL DEFAULT 'todo', added INTEGER NOT NULL DEFAULT 0,
    proof TEXT NOT NULL DEFAULT '', link TEXT NOT NULL DEFAULT '', reason TEXT NOT NULL DEFAULT '',
    started_at INTEGER, done_at INTEGER
);
CREATE TABLE decisions (
    id TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL, question TEXT NOT NULL, why TEXT NOT NULL DEFAULT '', detail TEXT NOT NULL DEFAULT '',
    options TEXT NOT NULL, recommended INTEGER NOT NULL DEFAULT 0, fingerprint TEXT NOT NULL DEFAULT '', subject TEXT NOT NULL DEFAULT '',
    answer TEXT, created_at INTEGER NOT NULL, answered_at INTEGER, seen_at INTEGER,
    told_at INTEGER, phone_at INTEGER, reminders INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE facts (
    id INTEGER PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    what TEXT NOT NULL, matters TEXT NOT NULL, at INTEGER NOT NULL, known_at INTEGER, how TEXT
);
CREATE TABLE messages (
    id INTEGER PRIMARY KEY, project TEXT, who TEXT NOT NULL, text TEXT NOT NULL,
    details TEXT NOT NULL DEFAULT '', choices TEXT NOT NULL DEFAULT '[]', at INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Working,
    /// Until `wake_at`: a usage limit, a review, CI.
    Waiting,
    NeedsYou,
    Paused,
    Stalled,
    Done,
}

/// What the session in front of a project is there to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Plan,
    Work,
    /// A fresh session that checks finished steps. Only it can tick them.
    Check,
}

/// Words stored in a column, the same as in JSON.
fn word<T: Serialize>(t: T) -> String {
    serde_json::to_value(t).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}
fn unword<T: serde::de::DeserializeOwned>(s: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(s)).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub goal: String,
    pub limits: String,
    pub folder: String,
    /// Where the worker works: a git worktree, or the folder itself.
    pub work_dir: String,
    pub branch: String,
    pub state: State,
    pub headline: String,
    pub next: String,
    pub session: Option<String>,
    pub role: Role,
    /// A prompt was sent and its turn hasn't been dealt with yet.
    #[serde(rename = "busy")]
    pub turn_open: bool,
    #[serde(skip)]
    pub reported: bool,
    #[serde(skip)]
    pub nudged: bool,
    /// What to tell the worker next: answers and instructions from the person.
    #[serde(skip)]
    pub say: String,
    /// The next prompt starts a new session.
    #[serde(skip)]
    pub fresh: bool,
    #[serde(skip)]
    pub turns_day: String,
    pub turns: i64,
    pub max_turns: i64,
    /// Turns since a step last passed its check.
    #[serde(skip)]
    pub idle_turns: i64,
    pub wake_at: Option<i64>,
    /// The state once the turn in progress ends, from its report.
    #[serde(skip)]
    pub after: State,
    /// Finished, and the person hasn't been told yet.
    #[serde(skip)]
    pub tell_done: bool,
    /// "Knew that" minus "Tell me more": how much plan news to leave out.
    #[serde(skip)]
    pub knew: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Project {
    fn row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            title: r.get("title")?,
            goal: r.get("goal")?,
            limits: r.get("limits")?,
            folder: r.get("folder")?,
            work_dir: r.get("work_dir")?,
            branch: r.get("branch")?,
            state: unword(r.get("state")?)?,
            headline: r.get("headline")?,
            next: r.get("next")?,
            session: r.get("session")?,
            role: unword(r.get("role")?)?,
            turn_open: r.get("turn_open")?,
            reported: r.get("reported")?,
            nudged: r.get("nudged")?,
            say: r.get("say")?,
            fresh: r.get("fresh")?,
            turns_day: r.get("turns_day")?,
            turns: r.get("turns")?,
            max_turns: r.get("max_turns")?,
            idle_turns: r.get("idle_turns")?,
            wake_at: r.get("wake_at")?,
            after: unword(r.get("after")?)?,
            tell_done: r.get("tell_done")?,
            knew: r.get("knew")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
        })
    }

    /// Add to what the worker is told next.
    pub fn tell(&mut self, line: &str) {
        if !self.say.is_empty() {
            self.say.push('\n');
        }
        self.say.push_str(line.trim());
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub id: String,
    pub project: String,
    pub title: String,
    pub done_means: String,
    /// `worker` or `you`.
    pub owner: String,
    /// `todo`, `now`, `check` (claimed, not checked yet), `done` or `skipped`.
    pub state: String,
    pub added: bool,
    pub proof: String,
    pub link: String,
    /// Why it was reopened.
    pub reason: String,
    pub started_at: Option<i64>,
    pub done_at: Option<i64>,
}

impl Step {
    fn row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            project: r.get("project")?,
            title: r.get("title")?,
            done_means: r.get("done_means")?,
            owner: r.get("owner")?,
            state: r.get("state")?,
            added: r.get("added")?,
            proof: r.get("proof")?,
            link: r.get("link")?,
            reason: r.get("reason")?,
            started_at: r.get("started_at")?,
            done_at: r.get("done_at")?,
        })
    }
    pub fn open(&self) -> bool {
        !matches!(self.state.as_str(), "done" | "skipped")
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    pub id: String,
    pub project: String,
    /// `gate` (an action to approve), `question`, `drop_step`, `stuck` or `budget`.
    pub kind: String,
    pub question: String,
    pub why: String,
    /// The exact action, for a gate.
    pub detail: String,
    pub options: Vec<String>,
    pub recommended: usize,
    #[serde(skip)]
    pub fingerprint: String,
    /// The step a `drop_step` card is about.
    #[serde(skip)]
    pub subject: String,
    pub answer: Option<String>,
    pub created_at: i64,
    pub answered_at: Option<i64>,
    #[serde(skip)]
    pub seen_at: Option<i64>,
    #[serde(skip)]
    pub told_at: Option<i64>,
    #[serde(skip)]
    pub phone_at: Option<i64>,
    #[serde(skip)]
    pub reminders: i64,
}

impl Decision {
    fn row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            project: r.get("project")?,
            kind: r.get("kind")?,
            question: r.get("question")?,
            why: r.get("why")?,
            detail: r.get("detail")?,
            options: serde_json::from_str(&r.get::<_, String>("options")?).unwrap_or_default(),
            recommended: r.get::<_, i64>("recommended")? as usize,
            fingerprint: r.get("fingerprint")?,
            subject: r.get("subject")?,
            answer: r.get("answer")?,
            created_at: r.get("created_at")?,
            answered_at: r.get("answered_at")?,
            seen_at: r.get("seen_at")?,
            told_at: r.get("told_at")?,
            phone_at: r.get("phone_at")?,
            reminders: r.get("reminders")?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Fact {
    pub id: i64,
    pub project: String,
    pub what: String,
    /// `decision`, `plan` or `result`.
    pub matters: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: i64,
    pub project: Option<String>,
    /// `you` or `cspa`.
    pub who: String,
    pub text: String,
    pub details: String,
    /// Projects to pick from, when it isn't clear which one was meant.
    pub choices: Vec<String>,
    pub at: i64,
}

pub struct Store {
    conn: Connection,
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        let v: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if v > SCHEMA_VERSION {
            bail!("the assistant's records (v{v}) are from a newer Commonshell");
        }
        if v < 1 {
            conn.execute_batch(&format!("BEGIN; {SCHEMA_V1} PRAGMA user_version = 1; COMMIT;"))?;
        }
        Ok(Self { conn })
    }

    pub fn add_project(&self, title: &str, goal: &str, limits: &str, folder: &str, now: i64) -> Result<Project> {
        let id = new_id();
        self.conn.execute(
            "INSERT INTO projects (id, title, goal, limits, folder, state, headline, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,'working','Starting',?6,?6)",
            params![id, title, goal, limits, folder, now],
        )?;
        self.project(&id)
    }

    pub fn project(&self, id: &str) -> Result<Project> {
        self.conn
            .query_row("SELECT * FROM projects WHERE id = ?1", [id], Project::row)
            .optional()?
            .context("no such project")
    }

    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut q = self.conn.prepare("SELECT * FROM projects ORDER BY created_at, rowid")?;
        let rows = q.query_map([], Project::row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn project_of_session(&self, session: &str) -> Result<Option<Project>> {
        Ok(self.conn.query_row("SELECT * FROM projects WHERE session = ?1", [session], Project::row).optional()?)
    }

    pub fn save(&self, p: &Project, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET title=?2, goal=?3, limits=?4, work_dir=?5, branch=?6, state=?7, headline=?8, next=?9, session=?10, role=?11,
             turn_open=?12, reported=?13, nudged=?14, say=?15, fresh=?16, turns_day=?17, turns=?18, max_turns=?19, idle_turns=?20, wake_at=?21,
             after=?22, tell_done=?23, knew=?24, updated_at=?25 WHERE id=?1",
            params![
                p.id, p.title, p.goal, p.limits, p.work_dir, p.branch, word(p.state), p.headline, p.next, p.session, word(p.role), p.turn_open,
                p.reported, p.nudged, p.say, p.fresh, p.turns_day, p.turns, p.max_turns, p.idle_turns, p.wake_at, word(p.after), p.tell_done, p.knew, now
            ],
        )?;
        Ok(())
    }

    /// Take a project off the list. Its folder, branch and sessions stay.
    pub fn remove_project(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM messages WHERE project = ?1", [id])?;
        self.conn.execute("DELETE FROM projects WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn add_step(&self, project: &str, title: &str, done_means: &str, owner: &str, added: bool) -> Result<Step> {
        let id = new_id();
        self.conn.execute(
            "INSERT INTO steps (id, project, position, title, done_means, owner, added)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(position), 0) + 1 FROM steps WHERE project = ?2), ?3, ?4, ?5, ?6)",
            params![id, project, title, done_means, owner, added],
        )?;
        self.step(&id)
    }

    pub fn step(&self, id: &str) -> Result<Step> {
        self.conn.query_row("SELECT * FROM steps WHERE id = ?1", [id], Step::row).optional()?.context("no such step")
    }

    pub fn steps(&self, project: &str) -> Result<Vec<Step>> {
        let mut q = self.conn.prepare("SELECT * FROM steps WHERE project = ?1 ORDER BY position")?;
        let rows = q.query_map([project], Step::row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_step(&self, s: &Step) -> Result<()> {
        self.conn.execute(
            "UPDATE steps SET title=?2, done_means=?3, owner=?4, state=?5, added=?6, proof=?7, link=?8, reason=?9, started_at=?10, done_at=?11 WHERE id=?1",
            params![s.id, s.title, s.done_means, s.owner, s.state, s.added, s.proof, s.link, s.reason, s.started_at, s.done_at],
        )?;
        Ok(())
    }

    /// Put the project's steps in this order; ones not named keep theirs, after.
    pub fn order_steps(&mut self, project: &str, ids: &[String]) -> Result<()> {
        let now: Vec<String> = self.steps(project)?.into_iter().map(|s| s.id).collect();
        let mut order: Vec<&String> = ids.iter().filter(|i| now.contains(i)).collect();
        order.dedup();
        order.extend(now.iter().filter(|i| !ids.contains(i)));
        let tx = self.conn.transaction()?;
        for (n, id) in order.iter().enumerate() {
            tx.execute("UPDATE steps SET position = ?2 WHERE id = ?1", params![id, n as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_decision(&self, d: &Decision) -> Result<Decision> {
        let id = new_id();
        self.conn.execute(
            "INSERT INTO decisions (id, project, kind, question, why, detail, options, recommended, fingerprint, subject, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                id, d.project, d.kind, d.question, d.why, d.detail, serde_json::to_string(&d.options)?, d.recommended as i64, d.fingerprint,
                d.subject, d.created_at
            ],
        )?;
        self.decision(&id)
    }

    pub fn decision(&self, id: &str) -> Result<Decision> {
        self.conn.query_row("SELECT * FROM decisions WHERE id = ?1", [id], Decision::row).optional()?.context("no such decision")
    }

    pub fn open_decisions(&self) -> Result<Vec<Decision>> {
        let mut q = self.conn.prepare("SELECT * FROM decisions WHERE answered_at IS NULL ORDER BY created_at, rowid")?;
        let rows = q.query_map([], Decision::row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The person's latest answers in a project, newest last.
    pub fn answers(&self, project: &str, limit: i64) -> Result<Vec<Decision>> {
        let mut q = self.conn.prepare(
            "SELECT * FROM (SELECT *, rowid AS r FROM decisions WHERE project = ?1 AND kind = 'question' AND answer IS NOT NULL ORDER BY answered_at DESC, r DESC LIMIT ?2) ORDER BY answered_at, r",
        )?;
        let rows = q.query_map(params![project, limit], Decision::row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn answer(&self, id: &str, answer: &str, now: i64) -> Result<()> {
        let n = self.conn.execute("UPDATE decisions SET answer = ?2, answered_at = ?3 WHERE id = ?1 AND answered_at IS NULL", params![id, answer, now])?;
        if n == 0 {
            bail!("that was already answered");
        }
        Ok(())
    }

    pub fn save_telling(&self, d: &Decision) -> Result<()> {
        self.conn.execute(
            "UPDATE decisions SET seen_at = ?2, told_at = ?3, phone_at = ?4, reminders = ?5 WHERE id = ?1",
            params![d.id, d.seen_at, d.told_at, d.phone_at, d.reminders],
        )?;
        Ok(())
    }

    pub fn add_fact(&self, project: &str, what: &str, matters: &str, now: i64) -> Result<()> {
        // Saying the same thing again isn't news.
        self.conn.execute(
            "INSERT INTO facts (project, what, matters, at) SELECT ?1, ?2, ?3, ?4 WHERE NOT EXISTS (SELECT 1 FROM facts WHERE project = ?1 AND what = ?2)",
            params![project, what, matters, now],
        )?;
        Ok(())
    }

    /// What changed that the person doesn't know, most important first.
    pub fn unknown_facts(&self) -> Result<Vec<Fact>> {
        let mut q = self.conn.prepare(
            "SELECT f.* FROM facts f JOIN projects p ON p.id = f.project WHERE f.known_at IS NULL AND (f.matters <> 'plan' OR p.knew < 3)
             ORDER BY CASE f.matters WHEN 'decision' THEN 0 WHEN 'result' THEN 1 ELSE 2 END, f.at DESC, f.id DESC",
        )?;
        let rows = q.query_map([], |r| Ok(Fact { id: r.get("id")?, project: r.get("project")?, what: r.get("what")?, matters: r.get("matters")?, at: r.get("at")? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn know(&self, fact: i64, how: &str, now: i64) -> Result<Option<String>> {
        self.conn.execute("UPDATE facts SET known_at = COALESCE(known_at, ?2), how = COALESCE(how, ?3) WHERE id = ?1", params![fact, now, how])?;
        Ok(self.conn.query_row("SELECT project FROM facts WHERE id = ?1", [fact], |r| r.get(0)).optional()?)
    }

    /// Everything about one project is known: the person opened or closed it.
    pub fn know_project(&self, project: &str, how: &str, now: i64) -> Result<()> {
        self.conn.execute("UPDATE facts SET known_at = ?2, how = ?3 WHERE project = ?1 AND known_at IS NULL", params![project, now, how])?;
        Ok(())
    }

    /// Forget what CSPA thinks the person knows (and the news itself).
    pub fn clear_facts(&self) -> Result<()> {
        self.conn.execute_batch("DELETE FROM facts; UPDATE projects SET knew = 0;")?;
        Ok(())
    }

    pub fn add_message(&self, project: Option<&str>, who: &str, text: &str, details: &str, choices: &[String], now: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO messages (project, who, text, details, choices, at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![project, who, text, details, serde_json::to_string(choices)?, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn messages(&self, limit: i64) -> Result<Vec<Message>> {
        let mut q = self.conn.prepare("SELECT * FROM (SELECT * FROM messages ORDER BY id DESC LIMIT ?1) ORDER BY id")?;
        let rows = q.query_map([limit], |r| {
            Ok(Message {
                id: r.get("id")?,
                project: r.get("project")?,
                who: r.get("who")?,
                text: r.get("text")?,
                details: r.get("details")?,
                choices: serde_json::from_str(&r.get::<_, String>("choices")?).unwrap_or_default(),
                at: r.get("at")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A message's project was wrong, or picked from the choices.
    pub fn move_message(&self, id: i64, project: &str) -> Result<()> {
        self.conn.execute("UPDATE messages SET project = ?2, choices = '[]' WHERE id = ?1", params![id, project])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_and_its_checklist_survive_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assistant.db");
        let id = {
            let mut s = Store::open(&path).unwrap();
            let mut p = s.add_project("Shop", "Refunds work", "", "/code/shop", 5).unwrap();
            p.state = State::NeedsYou;
            p.role = Role::Check;
            p.tell("one");
            p.tell("two");
            s.save(&p, 6).unwrap();
            let a = s.add_step(&p.id, "A", "", "worker", false).unwrap();
            let b = s.add_step(&p.id, "B", "", "you", true).unwrap();
            s.order_steps(&p.id, &[b.id.clone(), "nope".into()]).unwrap();
            let order: Vec<_> = s.steps(&p.id).unwrap().into_iter().map(|s| s.id).collect();
            assert_eq!(order, [b.id, a.id]);
            p.id
        };
        let s = Store::open(&path).unwrap();
        let p = s.project(&id).unwrap();
        assert_eq!((p.state, p.role, p.say.as_str()), (State::NeedsYou, Role::Check, "one\ntwo"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        s.conn.pragma_update(None, "user_version", 99).unwrap();
        drop(s);
        assert!(Store::open(&path).is_err(), "a newer file is left alone");
    }

    #[test]
    fn news_is_told_until_known_and_never_twice() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("Shop", "g", "", "/", 0).unwrap();
        s.add_fact(&p.id, "Plan changed", "plan", 1).unwrap();
        s.add_fact(&p.id, "Refunds are live", "result", 2).unwrap();
        s.add_fact(&p.id, "Refunds are live", "result", 3).unwrap();
        let f = s.unknown_facts().unwrap();
        assert_eq!(f.iter().map(|f| f.what.as_str()).collect::<Vec<_>>(), ["Refunds are live", "Plan changed"]);
        s.know(f[0].id, "seen", 4).unwrap();
        s.add_fact(&p.id, "Refunds are live", "result", 5).unwrap();
        assert_eq!(s.unknown_facts().unwrap().len(), 1);
        let mut p = s.project(&p.id).unwrap();
        p.knew = 3;
        s.save(&p, 5).unwrap();
        assert!(s.unknown_facts().unwrap().is_empty(), "plan news is left out once it's always known");
    }

    #[test]
    fn a_decision_is_answered_once() {
        let s = Store::in_memory().unwrap();
        let p = s.add_project("Shop", "g", "", "/", 0).unwrap();
        let d = s.add_decision(&Decision {
            id: String::new(), project: p.id.clone(), kind: "question".into(), question: "Which?".into(), why: String::new(), detail: String::new(),
            options: vec!["A".into(), "B".into()], recommended: 1, fingerprint: String::new(), subject: String::new(), answer: None, created_at: 1,
            answered_at: None, seen_at: None, told_at: None, phone_at: None, reminders: 0,
        }).unwrap();
        s.answer(&d.id, "A", 2).unwrap();
        assert!(s.answer(&d.id, "B", 3).is_err());
        assert!(s.open_decisions().unwrap().is_empty());
        assert_eq!(s.answers(&p.id, 5).unwrap()[0].answer.as_deref(), Some("A"));
    }
}
