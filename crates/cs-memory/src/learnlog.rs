//! The learning log: an append-only record of what was learned and what
//! happened to it since, from which every count, trust level and "current
//! answer" is worked out when read. Nothing in it is ever changed or deleted,
//! except a learning the user deletes (see `deleted` below).
//!
//! - `learned`: a learning (an episode or a piece of research), as it was.
//! - `served`: it was put in front of an agent (recall, a stopped lookup, a tool).
//! - `graded`: a signal the hooks saw says it was `correct`, `partial` or `wrong`.
//! - `superseded_by`: a newer learning answers the same thing, with one line
//!   on why the old one no longer stands.
//! - `retired`: no longer offered (too old, say).
//! - `deleted`: the one exception to "nothing is deleted": the user deleted an
//!   episode, so its `learned` event is dropped and this tombstone (no text)
//!   is left in its place (see `forget`).
//!
//! An event's ID is the SHA-256 of its canonical JSON, so the same event made
//! twice is stored once, and merging two peers' logs is a set union by ID: in
//! any order, the result is the same. Reading orders events by time, then ID,
//! so every peer works out the same state from the same events.
//!
//! Each event has a scope: `private` (this person only), `project` (this
//! machine's agents on the project) or `shared` (the team). Only `shared`
//! events leave the machine, and only after a scan for secrets.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::research::Research;
use crate::{Episode, Ledger, Space};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    id TEXT PRIMARY KEY,          -- sha256 of the canonical event
    type TEXT NOT NULL,
    learning TEXT NOT NULL,       -- the learning it is about (its learned event's id)
    ref TEXT,                     -- learned episodes: the episode uuid
    at TEXT NOT NULL,
    scope TEXT NOT NULL,
    json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_learning ON events(learning);
CREATE INDEX IF NOT EXISTS events_ref ON events(ref);
CREATE TABLE IF NOT EXISTS learning_vecs (
    learning TEXT PRIMARY KEY,
    vec BLOB NOT NULL
);
";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Private,
    Project,
    Shared,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Private => "private",
            Scope::Project => "project",
            Scope::Shared => "shared",
        }
    }

    pub fn of_space(s: Space) -> Self {
        match s {
            Space::Private => Scope::Private,
            Space::Team => Scope::Shared,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    Correct,
    Partial,
    Wrong,
}

/// What a learning holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Learning {
    Episode(Episode),
    Research(Research),
}

// Learned events are rare next to served and graded ones, and short-lived in memory.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Body {
    Learned {
        learning: Learning,
    },
    Served {
        learning: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        /// recall, answer (stored answer given up front), offer, skip, tool
        mode: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
    },
    Graded {
        learning: String,
        grade: Grade,
        /// What the hooks saw (`fresh check asked`, `retried after skip`, `cargo test passed`, …).
        signal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    SupersededBy {
        learning: String,
        by: String,
        why: String,
    },
    Retired {
        learning: String,
        why: String,
    },
    /// A tombstone: the episode was deleted, its text is gone (see `forget`).
    /// `learning` is the episode's UUID, since its learned event is gone too.
    Deleted {
        learning: String,
        episode: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        team: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        author_by: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signed: Option<crate::forget::Deletion>,
    },
}

impl Body {
    fn type_name(&self) -> &'static str {
        match self {
            Body::Learned { .. } => "learned",
            Body::Served { .. } => "served",
            Body::Graded { .. } => "graded",
            Body::SupersededBy { .. } => "superseded_by",
            Body::Retired { .. } => "retired",
            Body::Deleted { .. } => "deleted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    /// RFC 3339, UTC.
    pub at: String,
    /// The device that made it (see [`device`]).
    pub by: String,
    pub scope: Scope,
    pub body: Body,
}

/// JSON with object keys sorted at every level: the bytes an ID is made from.
pub fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

fn hash(at: &str, by: &str, scope: Scope, body: &Body) -> String {
    let v = serde_json::json!({"at": at, "by": by, "scope": scope, "body": body});
    Sha256::digest(canonical(&v).as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

impl Event {
    pub fn new(at: &str, by: &str, scope: Scope, body: Body) -> Self {
        Self {
            id: hash(at, by, scope, &body),
            at: at.to_string(),
            by: by.to_string(),
            scope,
            body,
        }
    }

    /// The learning this event is about.
    pub fn learning(&self) -> &str {
        match &self.body {
            Body::Learned { .. } => &self.id,
            Body::Served { learning, .. }
            | Body::Graded { learning, .. }
            | Body::SupersededBy { learning, .. }
            | Body::Retired { learning, .. }
            | Body::Deleted { learning, .. } => learning,
        }
    }

    /// Whether the ID is the hash of the content (events from peers are checked).
    pub fn is_sound(&self) -> bool {
        self.id == hash(&self.at, &self.by, self.scope, &self.body)
            && chrono::DateTime::parse_from_rfc3339(&self.at).is_ok()
    }
}

/// Event times carry microseconds, so events made in the same second keep their order.
fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

/// This machine's ID in the log, made once.
pub fn device(ledger: &Ledger) -> Result<String> {
    if let Some(d) = ledger.get_meta("device")? {
        return Ok(d);
    }
    let d = uuid::Uuid::new_v4().to_string();
    ledger.conn().execute("INSERT OR IGNORE INTO meta (k, v) VALUES ('device', ?1)", [&d])?;
    Ok(ledger.get_meta("device")?.unwrap_or(d))
}

fn insert(ledger: &Ledger, e: &Event) -> Result<bool> {
    let reference = match &e.body {
        Body::Learned { learning: Learning::Episode(ep) } => Some(ep.uuid.clone()),
        Body::Deleted { episode, .. } => Some(episode.clone()),
        _ => None,
    };
    let n = ledger.conn().execute(
        "INSERT OR IGNORE INTO events (id, type, learning, ref, at, scope, json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            e.id,
            e.body.type_name(),
            e.learning(),
            reference,
            e.at,
            e.scope.as_str(),
            serde_json::to_string(e)?
        ],
    )?;
    Ok(n == 1)
}

/// Add an event made here, now.
pub fn append(ledger: &Ledger, scope: Scope, body: Body) -> Result<Event> {
    append_at(ledger, &now(), scope, body)
}

/// Add an event made here at a given time (migration keeps original times).
pub fn append_at(ledger: &Ledger, at: &str, scope: Scope, body: Body) -> Result<Event> {
    let e = Event::new(at, &device(ledger)?, scope, body);
    insert(ledger, &e)?;
    Ok(e)
}

/// Add a peer's events: a set union by ID. Events whose ID doesn't match
/// their content are dropped. Returns how many were new.
pub fn merge(ledger: &Ledger, events: &[Event]) -> Result<usize> {
    let mut added = 0;
    for e in events {
        if e.is_sound() && insert(ledger, e)? {
            added += 1;
        }
    }
    Ok(added)
}

/// Every event, oldest first (ties by ID): the same order on every peer.
pub fn all(ledger: &Ledger) -> Result<Vec<Event>> {
    events_where(ledger, "1", [])
}

/// Every event belonging to research learnings (those learned without an episode `ref`).
pub(crate) fn research_events(ledger: &Ledger) -> Result<Vec<Event>> {
    events_where(
        ledger,
        "learning IN (SELECT id FROM events WHERE type = 'learned' AND ref IS NULL)",
        [],
    )
}

/// Map of episode UUID → its lowest learned event ID, in one query.
pub(crate) fn episode_learnings(ledger: &Ledger) -> Result<HashMap<String, String>> {
    let mut stmt = ledger
        .conn()
        .prepare("SELECT ref, MIN(id) FROM events WHERE type = 'learned' AND ref IS NOT NULL GROUP BY ref")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn for_learning(ledger: &Ledger, learning: &str) -> Result<Vec<Event>> {
    events_where(ledger, "learning = ?1", [learning])
}

fn events_where(ledger: &Ledger, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Event>> {
    let mut stmt = ledger
        .conn()
        .prepare(&format!("SELECT json FROM events WHERE {sql} ORDER BY at, id"))?;
    let rows = stmt.query_map(args, |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for json in rows {
        // An event a newer client wrote, that this one can't read, is skipped.
        if let Ok(e) = serde_json::from_str::<Event>(&json?) {
            out.push(e);
        }
    }
    Ok(out)
}

/// What the events say about one learning.
#[derive(Debug, Clone)]
pub struct State {
    pub id: String,
    pub learned: Event,
    pub served: u32,
    /// (time, grade, signal, made on this device), oldest first.
    pub grades: Vec<(String, Grade, String, bool)>,
    /// The learning that replaced it, and why.
    pub superseded_by: Option<(String, String)>,
    pub retired: Option<String>,
}

impl State {
    pub fn learning(&self) -> &Learning {
        match &self.learned.body {
            Body::Learned { learning } => learning,
            _ => unreachable!("a state is built from its learned event"),
        }
    }

    pub fn current(&self) -> bool {
        self.superseded_by.is_none() && self.retired.is_none()
    }

    pub fn local_grades(&self) -> usize {
        self.grades.iter().filter(|g| g.3).count()
    }

    pub fn level(&self, now: chrono::DateTime<chrono::Utc>) -> u8 {
        crate::trust::level(&self.grades.iter().map(|g| (g.0.as_str(), g.1)).collect::<Vec<_>>(), now)
    }

    /// Learned on another device and never graded here.
    pub fn peer_only(&self, device: &str) -> bool {
        self.learned.by != device && self.local_grades() == 0
    }
}

/// Work out every learning's state from the events (any order in, same result out).
pub fn fold(events: &[Event], device: &str) -> BTreeMap<String, State> {
    let mut sorted: Vec<&Event> = events.iter().collect();
    sorted.sort_by(|a, b| (a.at.as_str(), a.id.as_str()).cmp(&(b.at.as_str(), b.id.as_str())));
    let mut states: BTreeMap<String, State> = BTreeMap::new();
    for e in &sorted {
        if let Body::Learned { .. } = e.body {
            states.insert(
                e.id.clone(),
                State {
                    id: e.id.clone(),
                    learned: (*e).clone(),
                    served: 0,
                    grades: Vec::new(),
                    superseded_by: None,
                    retired: None,
                },
            );
        }
    }
    // Replacements first, so a cycle (two peers replacing each with the other)
    // resolves the same way everywhere: the edge with the lowest ID wins.
    let mut edges: Vec<(&str, &str, &str, &str)> = sorted
        .iter()
        .filter_map(|e| match &e.body {
            Body::SupersededBy { learning, by, why } => Some((e.id.as_str(), learning.as_str(), by.as_str(), why.as_str())),
            _ => None,
        })
        .collect();
    edges.sort();
    for (_, old, new, why) in edges {
        if old == new || !states.contains_key(new) {
            continue;
        }
        let back = states.get(new).and_then(|s| s.superseded_by.as_ref()).is_some_and(|(b, _)| b == old);
        if let Some(s) = states.get_mut(old)
            && s.superseded_by.is_none()
            && !back
        {
            s.superseded_by = Some((new.to_string(), why.to_string()));
        }
    }
    for e in sorted {
        let Some(s) = states.get_mut(e.learning()) else { continue };
        match &e.body {
            Body::Served { .. } => s.served += 1,
            Body::Graded { grade, signal, .. } => s.grades.push((e.at.clone(), *grade, signal.clone(), e.by == device)),
            Body::Retired { why, .. } if s.retired.is_none() => s.retired = Some(why.clone()),
            _ => {}
        }
    }
    states
}

/// Every learning's state, as this device sees it.
pub fn states(ledger: &Ledger) -> Result<BTreeMap<String, State>> {
    Ok(fold(&all(ledger)?, &device(ledger)?))
}

/// The learning an episode is (its learned event's ID).
pub fn learning_of_episode(ledger: &Ledger, uuid: &str) -> Result<Option<String>> {
    Ok(ledger
        .conn()
        .query_row(
            "SELECT id FROM events WHERE ref = ?1 AND type = 'learned' ORDER BY id LIMIT 1",
            [uuid],
            |r| r.get(0),
        )
        .optional()?)
}

/// Log an episode as learned (once: the same episode is the same event).
pub fn learned_episode(ledger: &Ledger, e: &Episode) -> Result<String> {
    if let Some(id) = learning_of_episode(ledger, e.uuid.as_str())? {
        return Ok(id);
    }
    // At the episode's own time, so every peer logging it makes the same event.
    let ev = Event::new(
        &e.created_at,
        &format!("author:{}", e.author),
        Scope::of_space(e.space),
        Body::Learned { learning: Learning::Episode(e.clone()) },
    );
    insert(ledger, &ev)?;
    Ok(ev.id)
}

/// Events refused for sharing: (event ID, the kind of secret found).
pub type Refused = Vec<(String, &'static str)>;

/// The shared events to send a peer: only `shared` scope, and never one that
/// holds a secret (those are refused and listed, so they can be logged).
pub fn export(ledger: &Ledger) -> Result<(Vec<Event>, Refused)> {
    let mut out = Vec::new();
    let mut refused = Vec::new();
    for e in events_where(ledger, "scope = 'shared'", [])? {
        match crate::secrets::find(&serde_json::to_string(&e.body)?) {
            Some(kind) => refused.push((e.id.clone(), kind)),
            None => out.push(e),
        }
    }
    Ok((out, refused))
}

/// Move what the ledger held before the log into it, once: every episode and
/// research record as `learned`, every recorded reuse as `served`, at their
/// original times. Nothing is dropped from the old tables.
pub fn migrate(ledger: &Ledger) -> Result<usize> {
    if ledger.get_meta("log:migrated")?.is_some() {
        return Ok(0);
    }
    let mut n = 0;
    for e in ledger.all(None)? {
        if learning_of_episode(ledger, &e.uuid)?.is_none() {
            learned_episode(ledger, &e)?;
            n += 1;
        }
    }
    let legacy = crate::research::legacy_rows(ledger)?;
    let mut by_old_id: HashMap<String, String> = HashMap::new();
    for r in legacy {
        let at = r.created_at.clone();
        let ev = append_at(ledger, &at, Scope::Project, Body::Learned { learning: Learning::Research(r.clone()) })?;
        by_old_id.insert(r.id.clone(), ev.id);
        n += 1;
    }
    let mut stmt =
        ledger.conn().prepare("SELECT research_id, session, query, mode, at, searched_again FROM research_uses")?;
    let uses: Vec<(String, Option<String>, String, String, String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (rid, session, query, mode, at, again) in uses {
        let Some(learning) = by_old_id.get(&rid) else { continue };
        let at = chrono::DateTime::parse_from_rfc3339(&at)
            .map(|t| t.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .unwrap_or_else(|_| now());
        append_at(
            ledger,
            &at,
            Scope::Project,
            Body::Served { learning: learning.clone(), session: session.clone(), mode: mode.clone(), query: Some(query) },
        )?;
        if again == 1 && mode == "skip" {
            append_at(
                ledger,
                &at,
                Scope::Project,
                Body::Graded {
                    learning: learning.clone(),
                    grade: Grade::Partial,
                    signal: if mode == "skip" { "looked up again after it was stopped" } else { "looked up again after it was offered" }.into(),
                    session,
                },
            )?;
        }
        n += 1;
    }
    ledger.set_meta("log:migrated", &now())?;
    Ok(n)
}

/// A learning's cached embedding, or `None`.
pub fn vec_of(ledger: &Ledger, learning: &str) -> Result<Option<Vec<f32>>> {
    let blob: Option<Vec<u8>> = ledger
        .conn()
        .query_row("SELECT vec FROM learning_vecs WHERE learning = ?1", [learning], |r| r.get(0))
        .optional()?;
    Ok(blob.map(|b| b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()))
}

pub fn set_vec(ledger: &Ledger, learning: &str, vec: &[f32]) -> Result<()> {
    ledger.conn().execute(
        "INSERT OR REPLACE INTO learning_vecs (learning, vec) VALUES (?1, ?2)",
        params![learning, cs_core::embed::to_blob(vec)],
    )?;
    Ok(())
}

/// Check that a learning exists before an event refers to it.
pub fn known(ledger: &Ledger, learning: &str) -> Result<bool> {
    Ok(ledger
        .conn()
        .query_row("SELECT 1 FROM events WHERE id = ?1 AND type = 'learned'", [learning], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Refer to a learning that must exist.
pub fn require(ledger: &Ledger, learning: &str) -> Result<()> {
    if !known(ledger, learning)? {
        bail!("no learning {learning} in the log");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::ledger::Origin;

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("l.db")).unwrap();
        (dir, l)
    }

    fn research(q: &str, answer: &str) -> Research {
        Research {
            id: format!("s:{q}"),
            session: "s".into(),
            project: Some("app".into()),
            question: q.into(),
            queries: vec![q.into()],
            sources: vec!["https://example.com/a".into()],
            conclusion: answer.into(),
            created_at: "2026-11-10T10:00:00Z".into(),
            fetched_at: Some("2026-11-10T10:00:05Z".into()),
            learning: String::new(),
        }
    }

    #[test]
    fn ids_are_content_hashes_and_key_order_does_not_matter() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":{"y":[1,{"d":2,"c":3}],"x":null}}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":{"x":null,"y":[1,{"c":3,"d":2}]},"b":1}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        let e = Event::new("2026-11-12T00:00:00Z", "d1", Scope::Project, Body::Retired { learning: "x".into(), why: "old".into() });
        assert!(e.is_sound());
        let mut forged = e.clone();
        forged.body = Body::Retired { learning: "y".into(), why: "old".into() };
        assert!(!forged.is_sound());
    }

    #[test]
    fn merging_is_a_union_with_the_same_result_in_any_order() {
        let learned = Event::new(
            "2026-11-10T00:00:00Z",
            "peer-a",
            Scope::Shared,
            Body::Learned { learning: Learning::Research(research("q", "answer one, long enough to keep")) },
        );
        let l = learned.id.clone();
        let newer = Event::new(
            "2026-11-11T00:00:00Z",
            "peer-b",
            Scope::Shared,
            Body::Learned { learning: Learning::Research(research("q", "answer two")) },
        );
        let evs = [
            learned.clone(),
            newer.clone(),
            Event::new("2026-11-10T01:00:00Z", "peer-a", Scope::Shared, Body::Served { learning: l.clone(), session: None, mode: "recall".into(), query: None }),
            Event::new("2026-11-10T02:00:00Z", "peer-b", Scope::Shared, Body::Graded { learning: l.clone(), grade: Grade::Correct, signal: "t".into(), session: None }),
            // Two peers replaced each with the other: one edge must win, the same everywhere.
            Event::new("2026-11-11T01:00:00Z", "peer-a", Scope::Shared, Body::SupersededBy { learning: l.clone(), by: newer.id.clone(), why: "newer".into() }),
            Event::new("2026-11-11T01:00:00Z", "peer-b", Scope::Shared, Body::SupersededBy { learning: newer.id.clone(), by: l.clone(), why: "older".into() }),
        ];
        let summary = |order: &[usize]| {
            let (_d, ledger) = ledger();
            // Delivered in two halves, with repeats, in the given order.
            let picked: Vec<Event> = order.iter().map(|i| evs[*i].clone()).collect();
            merge(&ledger, &picked[..3]).unwrap();
            merge(&ledger, &picked).unwrap();
            merge(&ledger, &picked).unwrap();
            let all = all(&ledger).unwrap();
            let ids: Vec<String> = all.iter().map(|e| e.id.clone()).collect();
            let st = fold(&all, "me");
            let view: Vec<(String, u32, usize, Option<String>)> = st
                .values()
                .map(|s| (s.id.clone(), s.served, s.grades.len(), s.superseded_by.as_ref().map(|x| x.0.clone())))
                .collect();
            (ids, view)
        };
        let a = summary(&[0, 1, 2, 3, 4, 5]);
        let b = summary(&[5, 3, 1, 4, 2, 0]);
        let c = summary(&[2, 4, 0, 5, 1, 3]);
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(a.0.len(), 6);
        // Exactly one of the two survives the cycle.
        assert_eq!(a.1.iter().filter(|v| v.3.is_none()).count(), 1);
    }

    #[test]
    fn existing_learnings_round_trip_through_the_migration() {
        let (_d, l) = ledger();
        let mut e1 = Episode::new("me", Space::Private, Kind::Failed, Some("app".into()), "cargo fmt on cs-core")
            .with_reason(crate::Reason::new(Some("reformats 40 files"), Some("rustfmt touched files")));
        e1.agent = Some("kiro".into());
        let e2 = Episode::new("bob", Space::Team, Kind::Worked, None, "make deps first");
        // Episodes stored before the log existed (straight into the table).
        for (e, o) in [(&e1, Origin::Local), (&e2, Origin::Pulled)] {
            l.conn()
                .execute(
                    "INSERT INTO episodes (uuid, space, author, created_at, project, json, origin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![e.uuid, e.space.as_str(), e.author, e.created_at, e.project, serde_json::to_string(e).unwrap(), if o == Origin::Local { "local" } else { "pulled" }],
                )
                .unwrap();
        }
        let r = research("How do I notarize?", "Set APPLE_ID and run notarytool via tauri build.");
        l.conn()
            .execute(
                "INSERT INTO research (id, session, project, question, queries, sources, conclusion, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![r.id, r.session, r.project, r.question, serde_json::to_string(&r.queries).unwrap(), serde_json::to_string(&r.sources).unwrap(), r.conclusion, r.created_at],
            )
            .unwrap();
        l.conn()
            .execute(
                "INSERT INTO research_uses (research_id, session, query, mode, at, searched_again) VALUES (?1, 's9', 'notarize', 'skip', '2026-11-11T00:00:00+00:00', 1)",
                [&r.id],
            )
            .unwrap();
        l.conn().execute("DELETE FROM meta WHERE k = 'log:migrated'", []).unwrap();

        assert_eq!(migrate(&l).unwrap(), 4);
        assert_eq!(migrate(&l).unwrap(), 0, "once");
        let st = states(&l).unwrap();
        let mut episodes: Vec<Episode> = st
            .values()
            .filter_map(|s| match s.learning() {
                Learning::Episode(e) => Some(e.clone()),
                _ => None,
            })
            .collect();
        episodes.sort_by(|a, b| a.author.cmp(&b.author));
        assert_eq!(episodes, vec![e2.clone(), e1.clone()]);
        let (rs, rstate) = st
            .values()
            .find_map(|s| match s.learning() {
                Learning::Research(r) => Some((r.clone(), s.clone())),
                _ => None,
            })
            .unwrap();
        let mut want = r.clone();
        want.fetched_at = None; // the old table had no fetch date
        assert_eq!(rs, want);
        assert_eq!((rstate.served, rstate.grades.len()), (1, 1));
        assert_eq!(st.values().find(|s| matches!(s.learning(), Learning::Episode(e) if e.uuid == e1.uuid)).unwrap().learned.scope, Scope::Private);
        assert_eq!(st.values().find(|s| matches!(s.learning(), Learning::Episode(e) if e.uuid == e2.uuid)).unwrap().learned.scope, Scope::Shared);
    }

    #[test]
    fn only_shared_events_without_secrets_are_exported() {
        let (_d, l) = ledger();
        let ok = Episode::new("me", Space::Team, Kind::Worked, None, "run make deps before make app");
        let leak = Episode::new("me", Space::Team, Kind::Worked, None, "auth with ghp_abcdefghijklmnopqrstuvwxyz0123456789 to clone");
        let private = Episode::new("me", Space::Private, Kind::Worked, None, "my own note");
        for e in [&ok, &leak, &private] {
            learned_episode(&l, e).unwrap();
        }
        let (out, refused) = export(&l).unwrap();
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0].body, Body::Learned { learning: Learning::Episode(e) } if e.uuid == ok.uuid));
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].1, "GitHub token");
    }
}
