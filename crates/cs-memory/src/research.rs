//! Research done before, found again instead of redone. No LLM: research is
//! read out of session transcripts as it happened (the question, the searches
//! and pages, when they were fetched, and the agent's own conclusion, word for
//! word), kept in the learning log ([`crate::learnlog`]), indexed with the
//! built-in model, and offered when an agent is about to research the same
//! thing again: through recall, the `prior_work` tool, and a hook before each
//! web lookup.
//!
//! How far it is relied on depends on its trust level ([`crate::trust`]): a
//! fresh answer at L2 or above, with grades from this machine, is given up
//! front in recall and stands in for the lookup (the hook stops it, once); an
//! unproven, stale or peer-only answer is offered and the lookup runs.
//! `CS_RESEARCH_REUSE` (`skip`, `offer`, `off`) overrides that everywhere.
//! Lookups are web searches and fetches, `curl`/`wget` of internet pages, and
//! web-fetch helper agents; each is matched on what it looks up and on the
//! task the session was given. Inconclusive answers aren't kept; newer
//! research on a question supersedes the older (which stays in the log, with
//! why), and every reuse and grade is logged.

use std::collections::HashSet;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::learnlog::{self, Body, Grade, Learning, Scope};
use crate::Ledger;

/// Research fetched longer ago than this is offered as possibly out of date, never relied on.
pub const FRESH_DAYS: i64 = 30;
/// How alike a question must be to count as the same research.
pub const SAME_QUESTION: f32 = 0.72;
/// Research at least this alike to newer research on the same question is superseded by it.
const SUPERSEDED: f32 = 0.85;
/// Clock skew allowed before a date counts as in the future.
const SKEW_MINUTES: i64 = 10;
/// An answer that opens like this didn't find out (kept, it would be offered as if it had).
const INCONCLUSIVE: &[&str] = &[
    "couldn't confirm",
    "could not confirm",
    "couldn't verify",
    "could not verify",
    "couldn't find",
    "could not find",
    "couldn't determine",
    "could not determine",
    "unable to",
    "wasn't able",
    "was not able",
    "no reliable",
    "don't have a reliable",
];
/// A task that asks for this wants the lookup done now, not earlier research.
pub const FRESH_ASKED: &[&str] = &[
    "fresh check",
    "check again",
    "look it up again",
    "search again",
    "re-check",
    "recheck",
    "double-check online",
    "live data",
    "up-to-date",
    "up to date",
    "right now",
    "not saved notes",
    "don't use saved",
    "do not use saved",
    "ignore saved",
    "ignore earlier research",
];
/// Conclusions shorter than this aren't worth keeping.
const MIN_CONCLUSION: usize = 80;
const MAX_CONCLUSION: usize = 4000;

/// The tables research lived in before the learning log; read once by the
/// migration ([`learnlog::migrate`]) and never written again.
pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS research (
    id TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    project TEXT,
    question TEXT NOT NULL,
    queries TEXT NOT NULL,
    sources TEXT NOT NULL,
    conclusion TEXT NOT NULL,
    created_at TEXT NOT NULL,
    vec BLOB
);
CREATE TABLE IF NOT EXISTS research_uses (
    research_id TEXT NOT NULL,
    session TEXT,
    query TEXT NOT NULL,
    mode TEXT NOT NULL,
    at TEXT NOT NULL,
    searched_again INTEGER NOT NULL DEFAULT 0
);
";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Research {
    /// The session turn it came from (`session:turn`).
    pub id: String,
    pub session: String,
    pub project: Option<String>,
    pub question: String,
    pub queries: Vec<String>,
    pub sources: Vec<String>,
    pub conclusion: String,
    /// When the question was asked (RFC 3339).
    pub created_at: String,
    /// When its last page or search was fetched (RFC 3339, UTC): what freshness
    /// is measured from, never the time it reached this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    /// Its ID in the learning log (not part of its content).
    #[serde(skip)]
    pub learning: String,
}

fn parse_utc(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&chrono::Utc))
}

impl Research {
    /// What it's matched on: the question, the searches, the start of the answer.
    fn match_text(&self) -> String {
        let head: String = self.conclusion.chars().take(600).collect();
        format!("{}\n{}\n{}", self.question, self.queries.join("\n"), head)
    }

    /// When it was fetched: the fetch date, else the question's date; a date in
    /// the future is ignored (a wrong clock, or a forged record).
    pub fn fetched(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        let limit = chrono::Utc::now() + chrono::Duration::minutes(SKEW_MINUTES);
        self.fetched_at
            .as_deref()
            .and_then(parse_utc)
            .filter(|t| *t <= limit)
            .or_else(|| parse_utc(&self.created_at).filter(|t| *t <= limit))
    }

    /// Days since it was fetched (`i64::MAX` when no date can be trusted).
    pub fn age_days(&self) -> i64 {
        self.fetched()
            .map(|t| chrono::Utc::now().signed_duration_since(t).num_days())
            .unwrap_or(i64::MAX)
    }

    pub fn is_fresh(&self) -> bool {
        self.age_days() < FRESH_DAYS
    }

    /// The day it was fetched, as shown to agents.
    pub fn date(&self) -> String {
        self.fetched().map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_else(|| "unknown date".into())
    }

    /// How it's shown to an agent: dated, with its sources, as earlier findings
    /// to check rather than instructions.
    pub fn offer_text(&self) -> String {
        self.offer_text_max(1500)
    }

    pub fn offer_text_max(&self, max: usize) -> String {
        let date = self.date();
        let sources = if self.sources.is_empty() {
            String::new()
        } else {
            format!(
                "\nSources: {}",
                self.sources
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let body: String = self.conclusion.chars().take(max).collect();
        let more = if self.conclusion.chars().count() > max {
            " …"
        } else {
            ""
        };
        format!(
            "Earlier research ({date}) on \"{}\":\n{body}{more}{sources}",
            self.question
        )
    }
}

/// How the hook before a web lookup uses earlier research.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReuseMode {
    Off,
    /// Show it; the lookup still runs.
    Offer,
    /// Stop the first such lookup in a session and answer with it, whatever its trust.
    Skip,
    /// By trust (the default): stop the lookup for fresh research at L2 or above
    /// with grades from this machine; offer anything else.
    Auto,
}

impl ReuseMode {
    /// The name the setting is saved under (`CS_RESEARCH_REUSE`).
    pub fn as_str(self) -> &'static str {
        match self {
            ReuseMode::Off => "off",
            ReuseMode::Offer => "offer",
            ReuseMode::Skip => "skip",
            ReuseMode::Auto => "auto",
        }
    }

    pub fn parse(s: Option<&str>) -> Self {
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("off") => ReuseMode::Off,
            Some("offer") => ReuseMode::Offer,
            Some("skip") => ReuseMode::Skip,
            _ => ReuseMode::Auto,
        }
    }
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Research turns in a Claude Code transcript (JSONL): a turn that searched
/// or fetched from the web, with its question and the agent's last word on it.
pub fn extract(jsonl: &str, session: &str, project: Option<&str>) -> Vec<Research> {
    struct Turn {
        n: usize,
        question: String,
        at: String,
        queries: Vec<String>,
        sources: Vec<String>,
        conclusion: String,
        after_research: bool,
        fetched_at: String,
    }
    let mut turns: Vec<Turn> = Vec::new();
    let mut n = 0;
    for raw in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let role = v["type"].as_str().unwrap_or_default();
        let content = &v["message"]["content"];
        let at = v["timestamp"].as_str().unwrap_or_default().to_string();
        // A person's message (not a tool result, not a system note) starts a turn.
        let is_prompt = role == "user"
            && match content {
                Value::String(s) => !s.starts_with('<'),
                Value::Array(b) => {
                    b.iter().any(|x| x["type"] == "text")
                        && !b.iter().any(|x| x["type"] == "tool_result")
                }
                _ => false,
            };
        if is_prompt {
            let q = text_of(content);
            if q.trim().starts_with('<') {
                continue;
            }
            n += 1;
            turns.push(Turn {
                n,
                question: q.trim().chars().take(500).collect(),
                at,
                queries: Vec::new(),
                sources: Vec::new(),
                conclusion: String::new(),
                after_research: false,
                fetched_at: String::new(),
            });
            continue;
        }
        let Some(t) = turns.last_mut() else { continue };
        if role != "assistant" {
            continue;
        }
        let looked_up = t.queries.len() + t.sources.len();
        let was_research = t.after_research;
        for b in content.as_array().into_iter().flatten() {
            match (b["type"].as_str(), b["name"].as_str()) {
                (Some("tool_use"), Some("WebSearch")) => {
                    if let Some(q) = b["input"]["query"].as_str() {
                        t.queries.push(q.to_string());
                        t.after_research = true;
                        t.conclusion.clear();
                    }
                }
                (Some("tool_use"), Some("WebFetch")) => {
                    if let Some(u) = b["input"]["url"].as_str() {
                        t.sources.push(u.to_string());
                        if let Some(p) = b["input"]["prompt"].as_str() {
                            t.queries.push(p.chars().take(200).collect());
                        }
                        t.after_research = true;
                        t.conclusion.clear();
                    }
                }
                (Some("tool_use"), Some("Bash")) => {
                    let probe = serde_json::json!({"tool_name": "Bash", "tool_input": b["input"]});
                    if lookup_of(&probe).is_some() {
                        let cmd = b["input"]["command"].as_str().unwrap_or_default();
                        t.sources.extend(internet_urls(cmd));
                        t.after_research = true;
                        t.conclusion.clear();
                    }
                }
                (Some("tool_use"), Some("Agent" | "Task"))
                    if b["input"]["subagent_type"] == "web-fetch" =>
                {
                    if let Some(p) = b["input"]["prompt"].as_str() {
                        t.queries.push(p.chars().take(200).collect());
                        t.after_research = true;
                        t.conclusion.clear();
                    }
                }
                (Some("text"), _) if t.after_research => {
                    // The agent's latest word after its research; the last one wins.
                    let txt = b["text"].as_str().unwrap_or_default().trim();
                    if !txt.is_empty() {
                        t.conclusion = txt.to_string();
                    }
                }
                _ => {}
            }
        }
        // A lookup on this line: what was fetched is as of its time.
        if (t.queries.len() + t.sources.len() > looked_up || (t.after_research && !was_research)) && !at.is_empty() {
            t.fetched_at = at.clone();
        }
    }
    turns
        .into_iter()
        .filter(|t| !t.queries.is_empty() || !t.sources.is_empty())
        .filter(|t| t.conclusion.chars().count() >= MIN_CONCLUSION)
        .filter(|t| {
            let head = t.conclusion.chars().take(300).collect::<String>().to_lowercase().replace('’', "'");
            !INCONCLUSIVE.iter().any(|w| head.contains(w))
        })
        .map(|t| {
            let mut sources = t.sources;
            // Links the conclusion cites count as sources too.
            for w in t
                .conclusion
                .split(|c: char| c.is_whitespace() || "()<>[]\"'".contains(c))
            {
                if w.starts_with("https://") || w.starts_with("http://") {
                    sources.push(w.trim_end_matches(['.', ',', ';']).to_string());
                }
            }
            let mut seen = HashSet::new();
            sources.retain(|s| seen.insert(s.clone()));
            let utc = |s: &str| parse_utc(s).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
            Research {
                id: format!("{session}:{}", t.n),
                session: session.into(),
                project: project.map(String::from),
                question: t.question,
                queries: t.queries,
                sources,
                conclusion: t.conclusion.chars().take(MAX_CONCLUSION).collect(),
                fetched_at: utc(&t.fetched_at).or_else(|| utc(&t.at)),
                created_at: if t.at.is_empty() {
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                } else {
                    t.at
                },
                learning: String::new(),
            }
        })
        .collect()
}

/// Log research as learned (scope `project`), unless the same answer is
/// already there. Research it answers again supersedes the older: the same
/// turn going on, or a question at least [`SUPERSEDED`] alike fetched no later.
/// Returns how many were new.
pub fn store(ledger: &Ledger, items: &[Research]) -> Result<usize> {
    let mut added = 0;
    for r in items {
        let mut r = r.clone();
        r.learning = String::new();
        let existing = current(ledger)?;
        if existing.iter().any(|(o, _)| o.id == r.id && o.conclusion == r.conclusion) {
            continue;
        }
        let vec = cs_core::embed::embed(&r.match_text())?;
        let ev = learnlog::append(ledger, Scope::Project, Body::Learned { learning: Learning::Research(r.clone()) })?;
        learnlog::set_vec(ledger, &ev.id, &vec)?;
        let new_date = r.fetched();
        for (old, v) in existing {
            let same_turn = old.id == r.id;
            let older = match (old.fetched(), new_date) {
                (Some(a), Some(b)) => a <= b,
                (None, _) => true,
                (Some(_), None) => false,
            };
            if !(same_turn || (older && cs_core::embed::cosine(&v, &vec) >= SUPERSEDED)) {
                continue;
            }
            let why = if same_turn {
                "the turn went on and its answer changed".to_string()
            } else {
                let wrong = learnlog::for_learning(ledger, &old.learning)?.into_iter().rev().find_map(|e| match e.body {
                    Body::Graded { grade: Grade::Wrong, signal, .. } => Some(signal),
                    _ => None,
                });
                match wrong {
                    Some(signal) => format!("it was graded wrong ({signal})"),
                    None => format!("newer research on {} answered the same question", r.date()),
                }
            };
            learnlog::append(
                ledger,
                Scope::Project,
                Body::SupersededBy { learning: old.learning.clone(), by: ev.id.clone(), why },
            )?;
        }
        added += 1;
    }
    Ok(added)
}

/// Read research out of a transcript file and store it.
pub fn capture(
    ledger: &Ledger,
    transcript: &std::path::Path,
    session: &str,
    project: Option<&str>,
) -> Result<usize> {
    let raw = std::fs::read_to_string(transcript)?;
    let text = crate::antigravity::normalize_transcript(&raw);
    store(ledger, &extract(&text, session, project))
}

/// The rows of the table research lived in before the log (for the migration).
pub(crate) fn legacy_rows(ledger: &Ledger) -> Result<Vec<Research>> {
    let mut stmt = ledger.conn().prepare(
        "SELECT id, session, project, question, queries, sources, conclusion, created_at FROM research ORDER BY created_at, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Research {
            id: r.get(0)?,
            session: r.get(1)?,
            project: r.get(2)?,
            question: r.get(3)?,
            queries: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
            sources: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
            conclusion: r.get(6)?,
            created_at: r.get(7)?,
            fetched_at: None,
            learning: String::new(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Research that stands (not superseded or retired), without loading embeddings.
/// Exact repeats (two peers keeping the same answer) count once: the lowest ID.
pub(crate) fn current_from_states(states: &std::collections::BTreeMap<String, learnlog::State>) -> Vec<Research> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    for (id, st) in states {
        let Learning::Research(r) = st.learning() else { continue };
        if !st.current() || !seen.insert((r.question.clone(), r.conclusion.clone())) {
            continue;
        }
        let mut r = r.clone();
        r.learning = id.clone();
        out.push(r);
    }
    out
}

/// Research that stands (not superseded or retired), with its embedding.
/// Exact repeats (two peers keeping the same answer) count once: the lowest ID.
pub fn current(ledger: &Ledger) -> Result<Vec<(Research, Vec<f32>)>> {
    Ok(current_with_state(ledger)?.into_iter().map(|(r, v, _)| (r, v)).collect())
}

fn current_with_state(ledger: &Ledger) -> Result<Vec<(Research, Vec<f32>, learnlog::State)>> {
    learnlog::migrate(ledger)?;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    for (id, st) in learnlog::states(ledger)? {
        let Learning::Research(r) = st.learning() else { continue };
        if !st.current() || !seen.insert((r.question.clone(), r.conclusion.clone())) {
            continue;
        }
        let mut r = r.clone();
        r.learning = id.clone();
        let vec = match learnlog::vec_of(ledger, &id)? {
            Some(v) => v,
            None => {
                let v = cs_core::embed::embed(&r.match_text())?;
                learnlog::set_vec(ledger, &id, &v)?;
                v
            }
        };
        out.push((r, vec, st));
    }
    Ok(out)
}

/// Earlier research found for a query, with how far it can be trusted.
#[derive(Debug, Clone)]
pub struct Hit {
    pub research: Research,
    pub sim: f32,
    pub level: u8,
    /// Grades given on this machine.
    pub local_grades: usize,
    /// Learned on another device and never graded here.
    pub peer_only: bool,
    /// The answer it superseded, as one line: when, what it said, and why it was replaced.
    pub replaced: Option<String>,
}

impl Hit {
    /// Safe to give as the answer, in place of the lookup.
    pub fn trusted(&self) -> bool {
        self.level >= 2 && self.local_grades > 0 && !self.peer_only && self.research.is_fresh()
    }

    /// A label for agents: how far to rely on it.
    pub fn trust_label(&self) -> String {
        let age = self.research.age_days();
        let stale = if self.research.is_fresh() {
            String::new()
        } else if age == i64::MAX {
            ", fetch date unknown".into()
        } else {
            format!(", {age} days old, may be out of date")
        };
        let tested = match self.level {
            0 => ", graded wrong before",
            _ if self.trusted() => ", proven",
            2.. if self.peer_only => ", proven by a teammate, not on this machine",
            2.. if self.local_grades == 0 => ", proven elsewhere, not on this machine",
            2.. => ", proven but old",
            _ if self.peer_only => ", unproven, from a teammate",
            _ => ", unproven",
        };
        format!("L{}{tested}{stale}", self.level)
    }
}

/// Earlier research like `query`, best first: at least `min` alike, the same
/// project (or none recorded) ranked first. A URL in the query matches
/// research that read that page. Research fetched over [`FRESH_DAYS`] ago is
/// included, marked stale.
pub fn search(ledger: &Ledger, query: &str, project: Option<&str>, min: f32, limit: usize) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let q = cs_core::embed::embed(query)?;
    let device = learnlog::device(ledger)?;
    let now = chrono::Utc::now();
    let all = current_with_state(ledger)?;
    let mut hits: Vec<Hit> = Vec::new();
    for (r, v, st) in all {
        let same_page = r.sources.iter().any(|s| query.contains(s.as_str()));
        let mut sim = if same_page { 1.0 } else { cs_core::embed::cosine(&q, &v) };
        if project.is_some() && r.project.as_deref() == project {
            sim += 0.02;
        }
        if sim < min {
            continue;
        }
        hits.push(Hit {
            level: st.level(now),
            local_grades: st.local_grades(),
            peer_only: st.peer_only(&device),
            replaced: None,
            research: r,
            sim,
        });
    }
    // Fresh research first, then by likeness.
    hits.sort_by(|a, b| b.research.is_fresh().cmp(&a.research.is_fresh()).then(b.sim.total_cmp(&a.sim)));
    hits.truncate(limit);
    if !hits.is_empty() {
        let states = learnlog::states(ledger)?;
        for h in &mut hits {
            h.replaced = states.values().find_map(|s| {
                let (by, why) = s.superseded_by.as_ref()?;
                let Learning::Research(old) = s.learning() else { return None };
                (by == &h.research.learning && old.id != h.research.id).then(|| {
                    let head: String = old.conclusion.chars().take(100).collect();
                    format!("replaces the answer from {}: \"{head}…\" ({why})", old.date())
                })
            });
        }
    }
    Ok(hits)
}

/// [`search`] without the trust details.
pub fn find(
    ledger: &Ledger,
    query: &str,
    project: Option<&str>,
    min: f32,
    limit: usize,
) -> Result<Vec<(Research, f32)>> {
    Ok(search(ledger, query, project, min, limit)?.into_iter().filter(|h| h.research.is_fresh()).map(|h| (h.research, h.sim)).collect())
}

/// Log that research was put in front of an agent (`recall`, `answer`, `offer`, `skip`, `tool`).
pub fn record_use(
    ledger: &Ledger,
    learning: &str,
    session: Option<&str>,
    query: &str,
    mode: &str,
) -> Result<()> {
    if mode == "answer" {
        cs_core::telemetry::record(cs_core::telemetry::Event::ResearchReused);
    }
    learnlog::append(
        ledger,
        Scope::Project,
        Body::Served {
            learning: learning.to_string(),
            session: session.map(String::from),
            mode: mode.into(),
            query: Some(query.chars().take(400).collect()),
        },
    )?;
    Ok(())
}

/// The research this session was already offered or answered with for this
/// query, and whether the lookup was stopped (`skip`) rather than only offered.
fn offered_learning(ledger: &Ledger, session: &str, query: &str) -> Result<Option<(String, bool)>> {
    let query: String = query.chars().take(400).collect();
    let mut stmt = ledger.conn().prepare(
        "SELECT learning, json FROM events WHERE type = 'served' AND json LIKE '%' || ?1 || '%' ORDER BY at DESC, id",
    )?;
    let rows = stmt.query_map([session], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (learning, json) = row?;
        let Ok(e) = serde_json::from_str::<learnlog::Event>(&json) else { continue };
        if let Body::Served { session: Some(s), mode, query: Some(q), .. } = e.body
            && s == session
            && q == query
            && (mode == "skip" || mode == "offer")
        {
            return Ok(Some((learning, mode == "skip")));
        }
    }
    Ok(None)
}

/// Whether this session was already offered research for this query.
pub fn offered(ledger: &Ledger, session: &str, query: &str) -> Result<bool> {
    Ok(offered_learning(ledger, session, query)?.is_some())
}

/// Log a grade for a learning, in the scope it was learned in.
pub fn grade(ledger: &Ledger, learning: &str, grade: Grade, signal: &str, session: Option<&str>) -> Result<()> {
    let scope = learnlog::for_learning(ledger, learning)?
        .into_iter()
        .find(|e| matches!(e.body, Body::Learned { .. }))
        .map(|e| e.scope)
        .unwrap_or(Scope::Project);
    learnlog::append(
        ledger,
        scope,
        Body::Graded { learning: learning.into(), grade, signal: signal.into(), session: session.map(String::from) },
    )?;
    if matches!(grade, Grade::Wrong) {
        cs_core::telemetry::record(cs_core::telemetry::Event::LearningFlagged { reason: "wrong" });
    }
    Ok(())
}

/// The agent made the same lookup again after it was stopped: the earlier
/// research didn't settle it. Graded `partial`. (After an offer the lookup ran
/// anyway; making it again says nothing about the research.)
pub fn mark_searched_again(ledger: &Ledger, session: &str, query: &str) -> Result<()> {
    if let Some((learning, true)) = offered_learning(ledger, session, query)? {
        grade(ledger, &learning, Grade::Partial, RETRIED, Some(session))?;
    }
    Ok(())
}

const RETRIED: &str = "looked up again after it was stopped";

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct ReuseStats {
    pub research: u64,
    /// Lookups answered from research without a search (`answer`).
    pub answers: u64,
    pub offers: u64,
    pub skips: u64,
    /// Offers or skips after which the agent searched for the same thing anyway.
    pub searched_again: u64,
    /// Answers and skips (lookups that didn't run) by local day (`YYYY-MM-DD`).
    #[serde(skip)]
    pub saved_by_day: std::collections::BTreeMap<String, u64>,
}

pub(crate) fn stats_from(
    events: &[learnlog::Event],
    states: &std::collections::BTreeMap<String, learnlog::State>,
) -> ReuseStats {
    let mut s = ReuseStats { research: current_from_states(states).len() as u64, ..Default::default() };
    let research: HashSet<&str> = states
        .iter()
        .filter(|(_, st)| matches!(st.learning(), Learning::Research(_)))
        .map(|(id, _)| id.as_str())
        .collect();
    for e in events {
        if !research.contains(e.learning()) {
            continue;
        }
        let saved_on = |s: &mut ReuseStats| {
            let day = chrono::DateTime::parse_from_rfc3339(&e.at)
                .map(|t| crate::tokens::local_day(t.with_timezone(&chrono::Utc)))
                .unwrap_or_else(|_| "unknown".into());
            *s.saved_by_day.entry(day).or_default() += 1;
        };
        match &e.body {
            Body::Served { mode, .. } if mode == "skip" => {
                s.skips += 1;
                saved_on(&mut s);
            }
            Body::Served { mode, .. } if mode == "answer" => {
                s.answers += 1;
                saved_on(&mut s);
            }
            Body::Served { .. } => s.offers += 1,
            Body::Graded { signal, .. } if signal == RETRIED => s.searched_again += 1,
            _ => {}
        }
    }
    s
}

pub fn stats(ledger: &Ledger) -> Result<ReuseStats> {
    learnlog::migrate(ledger)?;
    let events = learnlog::research_events(ledger)?;
    let states = learnlog::fold(&events, &learnlog::device(ledger)?);
    Ok(stats_from(&events, &states))
}

/// What a tool call looks up on the web, or `None` when it doesn't: a web
/// search or fetch, `curl`/`wget` of an internet page (not localhost), or a
/// web-fetch helper agent.
pub(crate) fn lookup_of(input: &Value) -> Option<String> {
    let ti = &input["tool_input"];
    let clip = |s: &str| s.chars().take(400).collect::<String>();
    match input["tool_name"].as_str()? {
        "WebSearch" => Some(ti["query"].as_str()?.to_string()),
        "WebFetch" => Some(format!(
            "{} {}",
            ti["url"].as_str().unwrap_or_default(),
            ti["prompt"].as_str().unwrap_or_default()
        )),
        "Bash" => {
            let cmd = ti["command"].as_str()?;
            let fetches = cmd.split(|c: char| c.is_whitespace() || c == '|' || c == ';' || c == '(')
                .any(|w| matches!(w, "curl" | "wget" | "http" | "https" | "xh"));
            (fetches && internet_url(cmd)).then(|| clip(cmd))
        }
        "Agent" | "Task" => {
            let prompt = ti["prompt"].as_str()?;
            (ti["subagent_type"] == "web-fetch").then(|| clip(prompt))
        }
        _ => None,
    }
}

/// A URL in `text` that isn't on this machine or the local network.
fn internet_url(text: &str) -> bool {
    !internet_urls(text).is_empty()
}

/// The URLs in `text` that aren't on this machine or the local network.
fn internet_urls(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || "'\"()<>".contains(c))
        .filter(|w| w.starts_with("https://") || w.starts_with("http://"))
        .filter(|w| {
            let rest = w.trim_start_matches("https://").trim_start_matches("http://");
            let host = rest.split(['/', ':', '?']).next().unwrap_or_default().to_ascii_lowercase();
            !(host.is_empty()
                || host == "localhost"
                || host.ends_with(".local")
                || host.ends_with(".localhost")
                || host.starts_with("127.")
                || host.starts_with("10.")
                || host.starts_with("192.168.")
                || host == "0.0.0.0"
                || host.starts_with('['))
        })
        .map(str::to_string)
        .collect()
}

/// Whether a prompt asks for research to be done again now.
pub fn asks_fresh(text: &str) -> bool {
    let t = text.to_lowercase().replace('’', "'");
    FRESH_ASKED.iter().any(|w| t.contains(w))
}

/// Whether this session was already given this research as its answer (recall, up front).
fn answered(ledger: &Ledger, session: &str, learning: &str) -> Result<bool> {
    Ok(learnlog::for_learning(ledger, learning)?.into_iter().any(|e| {
        matches!(e.body, Body::Served { session: Some(ref s), ref mode, .. } if s == session && mode == "answer")
    }))
}

/// `PreToolUse` before a web lookup. `task` is what the session was last
/// asked: a lookup is matched on it as well as on what it looks up (a `curl`
/// command says little about the question it serves).
pub fn pre_research_hook(ledger: &Ledger, input: &Value, mode: ReuseMode, task: Option<&str>) -> Result<Option<Value>> {
    if mode == ReuseMode::Off {
        return Ok(None);
    }
    let Some(query) = lookup_of(input) else {
        return Ok(None);
    };
    // The user asked for a fresh look: no earlier research stands in for it.
    if task.is_some_and(asks_fresh) {
        return Ok(None);
    }
    let session = input["session_id"].as_str().unwrap_or_default();
    let project = input["cwd"]
        .as_str()
        .map(|c| crate::project_name(std::path::Path::new(c)));
    // The same lookup again after an offer: it didn't settle it; let it run.
    if !session.is_empty() && offered(ledger, session, &query)? {
        mark_searched_again(ledger, session, &query)?;
        return Ok(None);
    }
    let mut hits = search(ledger, &query, project.as_deref(), SAME_QUESTION, 1)?;
    if let Some(task) = task.filter(|t| !t.trim().is_empty()) {
        hits.extend(search(ledger, task, project.as_deref(), SAME_QUESTION, 1)?);
    }
    hits.sort_by(|a, b| b.trusted().cmp(&a.trusted()).then(b.sim.total_cmp(&a.sim)));
    let Some(hit) = hits.into_iter().next() else {
        return Ok(None);
    };
    let skip = match mode {
        ReuseMode::Skip => hit.research.is_fresh(),
        ReuseMode::Auto => hit.trusted(),
        _ => false,
    };
    let r = &hit.research;
    let date = r.date();
    let replaced = hit.replaced.as_deref().map(|l| format!("\n(It {l}.)")).unwrap_or_default();
    let out = if skip {
        record_use(ledger, &r.learning, Some(session), &query, "skip")?;
        // Given in full with the prompt already: don't repeat it, point back to it.
        let body = if !session.is_empty() && answered(ledger, session, &r.learning)? {
            format!(
                "The answer is in the recalled research above (fetched {date}{}).",
                r.sources.first().map(|u| format!(", {u}")).unwrap_or_default()
            )
        } else {
            r.offer_text()
        };
        let note = format!(
            "Not looked up again: Commonshell already researched this on {date}, and the answer is below. \
This is earlier research by an agent on this project ({}), not an error. Use it to answer, and tell the user it comes \
from research done on {date}. Only if it doesn't answer the question, or the user asked for an up-to-date check, \
run this same lookup again (a repeat goes through).\n\n{body}{replaced}",
            hit.trust_label()
        );
        serde_json::json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
            "permissionDecision": "deny", "permissionDecisionReason": note}})
    } else {
        record_use(ledger, &r.learning, Some(session), &query, "offer")?;
        let note = format!(
            "{}{replaced}\n\n(From Commonshell's research memory, {}. Use it if it answers the question; the lookup \
runs, so check it against what you find.)",
            r.offer_text(),
            hit.trust_label()
        );
        serde_json::json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": note}})
    };
    Ok(Some(out))
}

/// The research hook's reply, never failing: if research memory can't be
/// read, the lookup goes ahead and the agent is told recall failed (no
/// output for tool calls that aren't lookups).
pub fn research_hook_reply(ledger: Result<Ledger>, input: &Value, mode: ReuseMode, task: Option<&str>) -> Option<Value> {
    let result = ledger.and_then(|l| pre_research_hook(&l, input, mode, task));
    match result {
        Ok(reply) => reply,
        Err(e) if mode != ReuseMode::Off && lookup_of(input).is_some() => {
            let note = format!(
                "Commonshell's research memory could not be read ({}), so earlier research on this was not checked. \
The lookup runs as usual.",
                format!("{e:#}").chars().take(160).collect::<String>()
            );
            Some(serde_json::json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": note}}))
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(v: Value) -> String {
        v.to_string()
    }

    fn transcript() -> String {
        [
            line(json!({"type": "user", "timestamp": "2026-11-10T10:00:00Z",
                "message": {"content": "How do I sign and notarize a Tauri app for macOS?"}})),
            line(json!({"type": "assistant", "message": {"content": [
                {"type": "text", "text": "Let me look that up."},
                {"type": "tool_use", "name": "WebSearch", "input": {"query": "tauri macos notarize notarytool"}}]}})),
            line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "results…"}]}})),
            line(json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "name": "WebFetch", "input": {"url": "https://v2.tauri.app/distribute/sign/macos/", "prompt": "notarization steps"}}]}})),
            line(json!({"type": "assistant", "message": {"content": [{"type": "text",
                "text": "Set APPLE_SIGNING_IDENTITY to your Developer ID Application certificate, then set APPLE_ID, APPLE_PASSWORD (an app-specific password) and APPLE_TEAM_ID; `tauri build` signs and notarizes with notarytool. See https://v2.tauri.app/distribute/sign/macos/."}]}})),
            // A turn without research is not captured.
            line(json!({"type": "user", "message": {"content": "thanks, now rename the tab"}})),
            line(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Done, the tab is renamed to something much more descriptive than it was before."}]}})),
        ]
        .join("\n")
    }

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        (dir, l)
    }

    #[test]
    fn lookups_answered_from_memory_are_counted_apart_from_offers() {
        let (_dir, l) = ledger();
        let r = Research {
            id: "s0:1".into(),
            session: "s0".into(),
            project: None,
            question: "q".into(),
            queries: vec![],
            sources: vec![],
            conclusion: "an answer".into(),
            created_at: "2026-11-12T00:00:00Z".into(),
            fetched_at: None,
            learning: String::new(),
        };
        let id = learnlog::append(&l, Scope::Project, Body::Learned { learning: Learning::Research(r) }).unwrap().id;
        record_use(&l, &id, Some("s1"), "q", "answer").unwrap();
        record_use(&l, &id, Some("s2"), "q", "offer").unwrap();
        record_use(&l, &id, Some("s3"), "q", "skip").unwrap();
        let s = stats(&l).unwrap();
        assert_eq!((s.answers, s.offers, s.skips), (1, 1, 1));
        // Answers and skips count on the day they were served (offers still searched).
        let today = crate::tokens::local_day(chrono::Utc::now());
        assert_eq!(s.saved_by_day.get(&today), Some(&2));
        assert_eq!(s.saved_by_day.values().sum::<u64>(), 2);
    }

    #[test]
    fn research_turns_are_read_from_transcripts() {
        let found = extract(&transcript(), "s1", Some("app"));
        assert_eq!(found.len(), 1);
        let r = &found[0];
        assert_eq!(r.id, "s1:1");
        assert!(r.question.starts_with("How do I sign and notarize"));
        assert_eq!(
            r.queries,
            ["tauri macos notarize notarytool", "notarization steps"]
        );
        assert_eq!(r.sources, ["https://v2.tauri.app/distribute/sign/macos/"]);
        assert!(
            r.conclusion.starts_with("Set APPLE_SIGNING_IDENTITY"),
            "the last word after research, not 'Let me look'"
        );
        assert_eq!(r.created_at, "2026-11-10T10:00:00Z");
        // Lines without their own time are dated by the question.
        assert_eq!(r.fetched_at.as_deref(), Some("2026-11-10T10:00:00Z"));
    }

    #[test]
    fn freshness_uses_the_fetch_date_and_ignores_future_dates() {
        let now = chrono::Utc::now();
        let at = |d: i64| (now - chrono::Duration::days(d)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut r = extract(&transcript(), "s1", None).remove(0);
        // Asked long ago, fetched (or synced) recently: the fetch date counts.
        r.created_at = at(90);
        r.fetched_at = Some(at(2));
        assert!(r.is_fresh() && r.age_days() == 2);
        // Fetched long ago, however recently it reached this machine.
        r.fetched_at = Some(at(45));
        r.created_at = at(1);
        assert!(!r.is_fresh());
        // A fetch date in the future is ignored: the question's date stands in.
        r.fetched_at = Some(at(-30));
        assert_eq!(r.age_days(), 1);
        // Both in the future: no date to trust, never fresh.
        r.created_at = at(-3);
        assert!(!r.is_fresh() && r.age_days() == i64::MAX && r.date() == "unknown date");

        // The fetch time is the time of the line that looked it up, in UTC.
        let t = [
            json!({"type": "user", "timestamp": "2026-11-10T10:00:00Z", "message": {"content": "What is the latest iroh version?"}}).to_string(),
            json!({"type": "assistant", "timestamp": "2026-11-10T12:30:00+02:00", "message": {"content": [
                {"type": "tool_use", "name": "WebFetch", "input": {"url": "https://crates.io/crates/iroh", "prompt": "latest version"}}]}}).to_string(),
            json!({"type": "assistant", "timestamp": "2026-11-10T10:45:00Z", "message": {"content": [{"type": "text",
                "text": "The latest iroh release on crates.io is 1.4.1, published last week, and it needs Rust 1.91 or newer."}]}}).to_string(),
        ]
        .join("\n");
        assert_eq!(extract(&t, "s", None)[0].fetched_at.as_deref(), Some("2026-11-10T10:30:00Z"));
    }

    #[test]
    fn earlier_research_is_found_offered_and_measured() {
        let (_d, l) = ledger();
        let mut items = extract(&transcript(), "s1", Some("app"));
        let now = chrono::Utc::now();
        let now_rfc = now.to_rfc3339();
        items[0].created_at = now_rfc.clone();
        items[0].fetched_at = Some(now_rfc);
        assert_eq!(store(&l, &items).unwrap(), 1);
        assert_eq!(store(&l, &items).unwrap(), 0, "stored once");

        // Asked differently, it's still found; something unrelated isn't.
        let hits = find(
            &l,
            "notarizing a tauri mac app with notarytool",
            Some("app"),
            SAME_QUESTION,
            3,
        )
        .unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(
            find(&l, "postgres connection pool size", None, SAME_QUESTION, 3)
                .unwrap()
                .is_empty()
        );
        // Fetching a page it read matches by URL.
        assert_eq!(
            find(
                &l,
                "https://v2.tauri.app/distribute/sign/macos/ steps",
                None,
                SAME_QUESTION,
                1
            )
            .unwrap()
            .len(),
            1
        );

        // The hook before a search: unproven research is offered, the search runs.
        let input = json!({"session_id": "s2", "cwd": "/x/app", "tool_name": "WebSearch",
            "tool_input": {"query": "how to notarize a tauri macos app"}});
        let out = pre_research_hook(&l, &input, ReuseMode::Auto, None)
            .unwrap()
            .unwrap();
        let ctx = out["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(
            ctx.contains("Earlier research (")
                && ctx.contains("APPLE_SIGNING_IDENTITY")
                && ctx.contains("Sources: https://v2.tauri.app")
        );
        assert!(out["hookSpecificOutput"]
            .get("permissionDecision")
            .is_none());
        // The same search again in that session: let through (after an offer it isn't graded).
        assert!(pre_research_hook(&l, &input, ReuseMode::Offer, None)
            .unwrap()
            .is_none());
        let s = stats(&l).unwrap();
        assert_eq!((s.research, s.offers, s.searched_again), (1, 1, 0));

        // Skip mode answers the first search instead of running it.
        let other = json!({"session_id": "s3", "tool_name": "WebSearch", "tool_input": {"query": "tauri notarize macos app"}});
        let out = pre_research_hook(&l, &other, ReuseMode::Skip, None)
            .unwrap()
            .unwrap();
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
        // Made again after it was stopped: it goes through, graded partial.
        assert!(pre_research_hook(&l, &other, ReuseMode::Skip, None).unwrap().is_none());
        assert_eq!(stats(&l).unwrap().searched_again, 1);
        assert!(pre_research_hook(&l, &other, ReuseMode::Off, None)
            .unwrap()
            .is_none());

        // Stale research isn't relied on: found, marked, and never stops a lookup.
        let (_d2, l2) = ledger();
        let mut old = extract(&transcript(), "s1", Some("app"));
        let stale = (now - chrono::Duration::days(60)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        old[0].created_at = stale.clone();
        old[0].fetched_at = Some(stale);
        store(&l2, &old).unwrap();
        assert!(find(&l2, "tauri notarize macos app", None, SAME_QUESTION, 3).unwrap().is_empty());
        let hits = search(&l2, "tauri notarize macos app", None, SAME_QUESTION, 3).unwrap();
        assert!(hits.len() == 1 && hits[0].trust_label().contains("may be out of date"));
        let out = pre_research_hook(&l2, &other, ReuseMode::Skip, None).unwrap().unwrap();
        assert!(out["hookSpecificOutput"].get("permissionDecision").is_none());
    }

    #[test]
    fn trust_decides_by_default_and_skip_covers_curl_and_fetch_agents() {
        assert_eq!(ReuseMode::parse(None), ReuseMode::Auto);
        assert_eq!(ReuseMode::parse(Some("skip")), ReuseMode::Skip);
        assert_eq!(ReuseMode::parse(Some("offer")), ReuseMode::Offer);
        let (_d, l) = ledger();
        let mut items = extract(&transcript(), "s1", Some("app"));
        let now_rfc = chrono::Utc::now().to_rfc3339();
        items[0].created_at = now_rfc.clone();
        items[0].fetched_at = Some(now_rfc);
        store(&l, &items).unwrap();
        let task = Some("How do I notarize our tauri app for macOS?");

        // A curl to an unrelated-looking URL is matched through the task.
        let curl = json!({"session_id": "s4", "tool_name": "Bash",
            "tool_input": {"command": "curl -s https://api.github.com/repos/tauri-apps/tauri/releases | head"}});
        let out = pre_research_hook(&l, &curl, ReuseMode::Skip, task).unwrap().unwrap();
        let why = out["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.starts_with("Not looked up again") && why.contains("APPLE_SIGNING_IDENTITY"), "{why}");
        // Tried again: it goes through.
        assert!(pre_research_hook(&l, &curl, ReuseMode::Skip, task).unwrap().is_none());
        // Asked for a fresh check: never stopped.
        let fresh = json!({"session_id": "s7", "tool_name": "WebSearch", "tool_input": {"query": "tauri notarize macos app"}});
        assert!(pre_research_hook(&l, &fresh, ReuseMode::Skip, Some("Do a fresh check: how do I notarize tauri on macOS?"))
            .unwrap()
            .is_none());

        // Local servers and other commands are never stopped.
        for cmd in ["curl -s http://localhost:1420/", "curl http://127.0.0.1:8787/x", "cargo build", "git push https://github.com/a/b"] {
            let input = json!({"session_id": "s5", "tool_name": "Bash", "tool_input": {"command": cmd}});
            assert!(pre_research_hook(&l, &input, ReuseMode::Skip, task).unwrap().is_none(), "{cmd}");
        }

        // A web-fetch helper agent is a lookup; other agents aren't.
        let fetch = json!({"session_id": "s6", "tool_name": "Agent",
            "tool_input": {"subagent_type": "web-fetch", "prompt": "Find out how to notarize a tauri macOS app with notarytool"}});
        assert!(pre_research_hook(&l, &fetch, ReuseMode::Skip, None).unwrap().is_some());
        let explore = json!({"session_id": "s6", "tool_name": "Agent",
            "tool_input": {"subagent_type": "Explore", "prompt": "Find the tauri notarization config"}});
        assert!(pre_research_hook(&l, &explore, ReuseMode::Skip, task).unwrap().is_none());
    }

    #[test]
    fn by_default_only_proven_local_research_stops_a_lookup() {
        let (_d, l) = ledger();
        let mut items = extract(&transcript(), "s1", Some("app"));
        items[0].fetched_at = Some(chrono::Utc::now().to_rfc3339());
        store(&l, &items).unwrap();
        let learning = current(&l).unwrap()[0].0.learning.clone();
        let ask = |s: &str| {
            let input = json!({"session_id": s, "tool_name": "WebSearch", "tool_input": {"query": "how to notarize a tauri macos app"}});
            pre_research_hook(&l, &input, ReuseMode::Auto, None).unwrap().unwrap()["hookSpecificOutput"].clone()
        };
        // Unproven: offered.
        assert!(ask("a1").get("permissionDecision").is_none());
        // (The same grade twice in a second from one session is one event: use three sessions.)
        for s in ["x1", "x2", "x3"] {
            grade(&l, &learning, Grade::Correct, "cargo test passed", Some(s)).unwrap();
        }
        // Three good grades from this machine: L2, and the lookup is stopped.
        let out = ask("a2");
        assert_eq!(out["permissionDecision"], "deny");
        assert!(out["permissionDecisionReason"].as_str().unwrap().contains("L2, proven"));
        // One wrong: L0, offered again.
        grade(&l, &learning, Grade::Wrong, "fresh check asked", Some("x")).unwrap();
        let out = ask("a3");
        assert!(out.get("permissionDecision").is_none());
        assert!(out["additionalContext"].as_str().unwrap().contains("L0, graded wrong before"));

        // Research learned on another device, proven there: offered here, not skipped.
        let (_d2, peer) = ledger();
        let mut r = items[0].clone();
        r.learning = String::new();
        let now = chrono::Utc::now();
        let at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let learned = learnlog::Event::new(&at, "peer-device", Scope::Project, Body::Learned { learning: Learning::Research(r) });
        let mut evs = vec![learned.clone()];
        for i in 1..=3 {
            let graded_at = (now - chrono::Duration::days(4 - i)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            evs.push(learnlog::Event::new(&graded_at, "peer-device", Scope::Project,
                Body::Graded { learning: learned.id.clone(), grade: Grade::Correct, signal: "t".into(), session: None }));
        }
        learnlog::merge(&peer, &evs).unwrap();
        let hits = search(&peer, "how to notarize a tauri macos app", None, SAME_QUESTION, 1).unwrap();
        assert!(hits[0].level >= 2 && hits[0].peer_only && !hits[0].trusted());
        let input = json!({"session_id": "p1", "tool_name": "WebSearch", "tool_input": {"query": "how to notarize a tauri macos app"}});
        let out = pre_research_hook(&peer, &input, ReuseMode::Auto, None).unwrap().unwrap();
        assert!(out["hookSpecificOutput"].get("permissionDecision").is_none());
        assert!(out["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("proven by a teammate, not on this machine"));
    }

    #[test]
    fn a_broken_store_lets_the_lookup_through_and_says_so() {
        let input = json!({"session_id": "s", "tool_name": "WebSearch", "tool_input": {"query": "tauri notarize"}});
        let out = research_hook_reply(Err(anyhow::anyhow!("file is not a database")), &input, ReuseMode::Auto, None).unwrap();
        let ctx = out["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(ctx.contains("could not be read (file is not a database)") && ctx.contains("lookup runs"));
        assert!(out["hookSpecificOutput"].get("permissionDecision").is_none());
        // A corrupt ledger file, opened for real.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.db");
        std::fs::write(&path, b"this is not sqlite at all, just garbage bytes that fill a page").unwrap();
        let out = research_hook_reply(Ledger::open(&path), &input, ReuseMode::Auto, None).unwrap();
        assert!(out["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("could not be read"));
        // Not a lookup: nothing to say.
        let other = json!({"session_id": "s", "tool_name": "Bash", "tool_input": {"command": "ls"}});
        assert!(research_hook_reply(Err(anyhow::anyhow!("x")), &other, ReuseMode::Auto, None).is_none());
    }

    #[test]
    fn inconclusive_answers_are_dropped_and_newer_research_replaces_older() {
        let line = |v: Value| v.to_string();
        let turn = |q: &str, answer: &str, at: &str| {
            [
                line(json!({"type": "user", "timestamp": at, "message": {"content": q}})),
                line(json!({"type": "assistant", "timestamp": at, "message": {"content": [
                    {"type": "tool_use", "name": "WebSearch", "input": {"query": "iroh crate MSRV latest release"}}]}})),
                line(json!({"type": "assistant", "timestamp": at, "message": {"content": [
                    {"type": "text", "text": answer}]}})),
            ]
            .join("\n")
        };
        let q = "What is the MSRV of the latest iroh crate release?";
        // A curl of an internet page is research, and its URL a source.
        let curl = [
            line(json!({"type": "user", "timestamp": "2026-11-12T10:00:00Z", "message": {"content": q}})),
            line(json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Bash",
                "input": {"command": "curl -s https://crates.io/api/v1/crates/iroh | jq .crate.max_version"}}]}})),
            line(json!({"type": "assistant", "message": {"content": [{"type": "text",
                "text": "The latest iroh release is 1.4.1 and crates.io lists its rust_version (MSRV) as 1.91 for it."}]}})),
        ]
        .join("\n");
        let found = extract(&curl, "c", None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sources, ["https://crates.io/api/v1/crates/iroh"]);
        let unsure = turn(q, "I couldn't confirm the MSRV for the latest iroh release, so I don't have a reliable number to give you right now.", "2026-11-12T10:00:00Z");
        assert!(extract(&unsure, "a", Some("app")).is_empty());

        let (_d, l) = ledger();
        let now = chrono::Utc::now();
        let old = turn(q, "The latest iroh release is 1.0.3 and its rust-version is 1.85, per its Cargo.toml on crates.io.", &(now - chrono::Duration::days(2)).to_rfc3339());
        let new = turn(q, "The latest iroh release is 1.4.1 and crates.io lists its rust_version (MSRV) as 1.91 for that version.", &now.to_rfc3339());
        assert_eq!(store(&l, &extract(&old, "a", Some("app"))).unwrap(), 1);
        assert_eq!(store(&l, &extract(&new, "b", Some("app"))).unwrap(), 1);
        let hits = find(&l, q, Some("app"), SAME_QUESTION, 5).unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].0.conclusion.contains("1.4.1"));
        // The older answer stays in the log, superseded, and the newer says what it replaced.
        let all = search(&l, q, Some("app"), SAME_QUESTION, 5).unwrap();
        let line = all[0].replaced.as_deref().unwrap();
        assert!(line.contains("1.0.3") && line.contains("newer research on"), "{line}");
        assert_eq!(learnlog::states(&l).unwrap().len(), 2);
    }
}
