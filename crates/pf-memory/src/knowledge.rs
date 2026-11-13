//! What the agents have learned, for the Knowledge screen: totals, how often
//! learnings and research were put to use, growth by week, and a graph of
//! projects, topics, learnings and research. Every number is counted from
//! the ledger; nothing is estimated.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use chrono::{DateTime, Datelike, Duration, Utc};
use rusqlite::params;
use serde_json::{Value, json};

use crate::learnlog::{self, Grade, Learning, State};
use crate::{Episode, Kind, Ledger, Space};

pub(crate) const SCHEMA: &str = "
-- Each time a learning was given to an agent: in recall, or a search result.
CREATE TABLE IF NOT EXISTS episode_uses (
    uuid TEXT NOT NULL,
    via TEXT NOT NULL,
    at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS episode_uses_uuid ON episode_uses(uuid);
";

/// Upkeep's findings for a learning: (duplicate of, why stale, topic).
type Meta = (Option<String>, Option<String>, Option<String>);

/// Weeks of growth to show.
const WEEKS: i64 = 12;
/// Learnings shown in the graph at most (the most used, then the newest).
const MAX_GRAPH_LEARNINGS: usize = 300;

/// Note that these learnings were given to an agent (`via`: recall or search).
pub fn record_uses(ledger: &Ledger, uuids: &[String], via: &str) -> Result<()> {
    let at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    for uuid in uuids {
        ledger.conn().execute("INSERT INTO episode_uses (uuid, via, at) VALUES (?1, ?2, ?3)", params![uuid, via, at])?;
    }
    Ok(())
}

fn short(text: &str, n: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= n {
        return text;
    }
    let mut s: String = text.chars().take(n).collect();
    s.push('…');
    s
}

/// Monday of the week `t` falls in, as a date.
fn week_of(t: DateTime<Utc>) -> chrono::NaiveDate {
    let d = t.date_naive();
    d - Duration::days(d.weekday().num_days_from_monday() as i64)
}

/// Everything the Knowledge screen shows (see the module docs).
pub fn summary(ledger: &Ledger) -> Result<Value> {
    let c = ledger.conn();
    let mut episodes: Vec<(Episode, String)> = Vec::new();
    {
        let mut stmt = c.prepare("SELECT json, origin FROM episodes")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (json, origin) = row?;
            if let Ok(e) = serde_json::from_str::<Episode>(&json) {
                episodes.push((e, origin));
            }
        }
    }
    // Upkeep's findings: duplicates are left out, stale ones flagged, topics grouped.
    let mut meta: HashMap<String, Meta> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT uuid, dup_of, stale, topic FROM episode_meta")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?;
        for row in rows {
            let (uuid, m) = row?;
            meta.insert(uuid, m);
        }
    }
    let mut uses: HashMap<String, u64> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT uuid, COUNT(*) FROM episode_uses GROUP BY uuid")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (uuid, n) = row?;
            uses.insert(uuid, n as u64);
        }
    }
    let duplicates = episodes.iter().filter(|(e, _)| meta.get(&e.uuid).is_some_and(|m| m.0.is_some())).count();
    episodes.retain(|(e, _)| meta.get(&e.uuid).is_none_or(|m| m.0.is_none()));

    let mut kinds: BTreeMap<&str, u64> = BTreeMap::new();
    let mut agents: BTreeMap<String, u64> = BTreeMap::new();
    let mut projects: BTreeMap<String, u64> = BTreeMap::new();
    let (mut team, mut from_team, mut stale) = (0u64, 0u64, 0u64);
    for (e, origin) in &episodes {
        *kinds.entry(e.kind.as_str()).or_default() += 1;
        *agents.entry(e.agent.clone().unwrap_or_else(|| "claude".into())).or_default() += 1;
        *projects.entry(e.project.clone().unwrap_or_else(|| "other".into())).or_default() += 1;
        if e.space == Space::Team {
            team += 1;
        }
        if origin != "local" {
            from_team += 1;
        }
        if meta.get(&e.uuid).is_some_and(|m| m.1.is_some()) {
            stale += 1;
        }
    }
    let live: HashSet<&str> = episodes.iter().map(|(e, _)| e.uuid.as_str()).collect();
    let learning_uses: u64 = uses.iter().filter(|(u, _)| live.contains(u.as_str())).map(|(_, n)| n).sum();
    let learnings_used = uses.keys().filter(|u| live.contains(u.as_str())).count();
    let research = crate::research::stats(ledger)?;

    // Growth: learnings added each week, and the running total.
    let now = Utc::now();
    let first_week = week_of(now) - Duration::weeks(WEEKS - 1);
    let dates: Vec<DateTime<Utc>> = episodes
        .iter()
        .filter_map(|(e, _)| DateTime::parse_from_rfc3339(&e.created_at).ok().map(|d| d.with_timezone(&Utc)))
        .collect();
    let mut total = dates.iter().filter(|d| week_of(**d) < first_week).count() as u64;
    let growth: Vec<Value> = (0..WEEKS)
        .map(|i| {
            let week = first_week + Duration::weeks(i);
            let added = dates.iter().filter(|d| week_of(**d) == week).count() as u64;
            total += added;
            json!({"week": week.to_string(), "added": added, "total": total})
        })
        .collect();
    let since = dates.iter().min().map(|d| d.to_rfc3339());

    // The graph: projects, the topics learnings group into, learnings, research.
    let mut shown: Vec<&(Episode, String)> = episodes.iter().collect();
    shown.sort_by(|a, b| {
        let ua = uses.get(&a.0.uuid).copied().unwrap_or(0);
        let ub = uses.get(&b.0.uuid).copied().unwrap_or(0);
        ub.cmp(&ua).then_with(|| b.0.created_at.cmp(&a.0.created_at))
    });
    shown.truncate(MAX_GRAPH_LEARNINGS);
    let mut nodes: Vec<Value> = Vec::new();
    let mut edges: Vec<Value> = Vec::new();
    let mut have: HashSet<String> = HashSet::new();
    let mut linked: HashSet<String> = HashSet::new();
    let mut node = |nodes: &mut Vec<Value>, id: String, v: Value| {
        if have.insert(id) {
            nodes.push(v);
        }
    };
    for (e, origin) in &shown {
        let project = e.project.clone().unwrap_or_else(|| "other".into());
        let pid = format!("project:{project}");
        node(&mut nodes, pid.clone(), json!({"id": pid, "type": "project", "label": project}));
        let (_, why_stale, topic) = meta.get(&e.uuid).cloned().unwrap_or_default();
        let lid = format!("learning:{}", e.uuid);
        nodes.push(json!({
            "id": lid,
            "type": "learning",
            "label": short(&e.text, 80),
            "text": e.text,
            "why": e.why,
            "instead": e.instead,
            "kind": e.kind.as_str(),
            "project": project,
            "agent": e.agent.clone().unwrap_or_else(|| "claude".into()),
            "author": e.author,
            "team": e.space == Space::Team,
            "from_team": origin != "local",
            "created_at": e.created_at,
            "uses": uses.get(&e.uuid).copied().unwrap_or(0),
            "stale": why_stale,
            "topic": topic,
        }));
        match topic {
            Some(t) => {
                let tid = format!("topic:{project}:{t}");
                node(&mut nodes, tid.clone(), json!({"id": tid, "type": "topic", "label": t, "project": project}));
                edges.push(json!({"source": lid, "target": tid}));
                if linked.insert(format!("{tid}>{pid}")) {
                    edges.push(json!({"source": tid, "target": pid}));
                }
            }
            None => edges.push(json!({"source": lid, "target": pid})),
        }
    }
    {
        let states = crate::learnlog::states(ledger)?;
        let mut research = crate::research::current(ledger)?;
        research.sort_by(|a, b| b.0.created_at.cmp(&a.0.created_at));
        for (r, _) in research.into_iter().take(100) {
            let reused = states.get(&r.learning).map(|s| s.served).unwrap_or(0);
            let level = states.get(&r.learning).map(|s| s.level(Utc::now())).unwrap_or(1);
            let project = r.project.clone().unwrap_or_else(|| "other".into());
            let pid = format!("project:{project}");
            node(&mut nodes, pid.clone(), json!({"id": pid, "type": "project", "label": project}));
            let rid = format!("research:{}", r.learning);
            nodes.push(json!({
                "id": rid,
                "type": "research",
                "label": short(&r.question, 80),
                "text": r.question,
                "project": project,
                "created_at": r.fetched_at.clone().unwrap_or(r.created_at.clone()),
                "uses": reused,
                "level": level,
                "sources": r.sources,
            }));
            edges.push(json!({"source": rid, "target": pid}));
        }
    }

    let log = from_log(ledger, &episodes, &uses)?;

    let top: Vec<Value> = shown
        .iter()
        .filter(|(e, _)| uses.get(&e.uuid).copied().unwrap_or(0) > 0)
        .take(5)
        .map(|(e, _)| json!({"text": e.text, "kind": e.kind.as_str(), "uses": uses.get(&e.uuid).copied().unwrap_or(0)}))
        .collect();
    let topics = nodes.iter().filter(|n| n["type"] == "topic").count();

    Ok(json!({
        "totals": {
            "learnings": episodes.len(),
            "kinds": kinds,
            "agents": agents,
            "projects": projects.len(),
            "topics": topics,
            "team": team,
            "from_team": from_team,
            "stale": stale,
            "duplicates": duplicates,
        },
        "trust": log.trust,
        "grades": log.grades,
        "corrections": log.corrections,
        "guidance": log.guidance,
        "procedures": log.procedures,
        "shares_refused": log.shares_refused,
        "reuse": {
            "learning_uses": learning_uses,
            "learnings_used": learnings_used,
            "research": research.research,
            "research_offers": research.offers,
            "searches_skipped": research.skips,
            "searched_again": research.searched_again,
        },
        "growth": growth,
        "since": since,
        "graph": {"nodes": nodes, "edges": edges},
        "top": top,
    }))
}

/// What the learning log says beyond counts: trust levels, grades, the
/// corrections that were made, the guidance kept and the procedures learned.
struct FromLog {
    trust: Value,
    grades: Value,
    corrections: Vec<Value>,
    guidance: Value,
    procedures: Vec<Value>,
    shares_refused: u64,
}

/// How many learnings a list in the summary shows at most.
const LIST_LIMIT: usize = 12;

fn from_log(ledger: &Ledger, episodes: &[(Episode, String)], uses: &HashMap<String, u64>) -> Result<FromLog> {
    let now = Utc::now();
    let states = learnlog::states(ledger)?;
    let by_uuid: HashMap<&str, &State> = states
        .values()
        .filter_map(|s| match s.learning() {
            Learning::Episode(e) => Some((e.uuid.as_str(), s)),
            Learning::Research(_) => None,
        })
        .collect();
    let text_of = |s: &State| match s.learning() {
        Learning::Episode(e) => e.full_text(),
        Learning::Research(r) => r.question.clone(),
    };

    // Trust, counted over what is current (not superseded or retired).
    let mut learnings = [0u64; 4];
    for (e, _) in episodes {
        if let Some(s) = by_uuid.get(e.uuid.as_str()).filter(|s| s.current()) {
            learnings[s.level(now) as usize] += 1;
        }
    }
    let mut research = [0u64; 4];
    for s in states.values().filter(|s| s.current() && matches!(s.learning(), Learning::Research(_))) {
        research[s.level(now) as usize] += 1;
    }

    // Grades, and the corrections made (wrong grades, newest first).
    let (mut correct, mut partial, mut wrong) = (0u64, 0u64, 0u64);
    let mut corrections: Vec<(String, Value)> = Vec::new();
    for s in states.values() {
        for (at, grade, signal, _) in &s.grades {
            match grade {
                Grade::Correct => correct += 1,
                Grade::Partial => partial += 1,
                Grade::Wrong => {
                    wrong += 1;
                    let head: String = text_of(s).chars().take(160).collect();
                    corrections.push((
                        at.clone(),
                        json!({"text": head, "signal": signal, "at": at, "level": s.level(now), "kind": match s.learning() {
                            Learning::Research(_) => "research",
                            Learning::Episode(e) => e.kind.as_str(),
                        }}),
                    ));
                }
            }
        }
    }
    corrections.sort_by(|a, b| b.0.cmp(&a.0));

    // Guidance: how the user wants things done, and whether it has been confirmed.
    let mut guidance: Vec<Value> = Vec::new();
    let (mut g_total, mut g_confirmed) = (0u64, 0u64);
    for (e, _) in episodes.iter().filter(|(e, _)| e.text.starts_with(crate::guidance::PREFIX)) {
        g_total += 1;
        let s = by_uuid.get(e.uuid.as_str());
        let confirmed = s.is_some_and(|s| s.grades.iter().any(|g| g.1 == Grade::Correct));
        g_confirmed += u64::from(confirmed);
        if guidance.len() < LIST_LIMIT {
            guidance.push(json!({
                "text": e.text.trim_start_matches(crate::guidance::PREFIX),
                "confirmed": confirmed,
                "level": s.map(|s| s.level(now)).unwrap_or(1),
                "uses": uses.get(&e.uuid).copied().unwrap_or(0),
                "created_at": e.created_at,
            }));
        }
    }

    // Procedures: what a failed command was replaced with, and how to check it.
    let mut procedures: Vec<Value> = Vec::new();
    for (e, _) in episodes.iter().filter(|(e, _)| e.kind == Kind::Procedure) {
        let Some(p) = &e.procedure else { continue };
        if procedures.len() >= LIST_LIMIT {
            break;
        }
        procedures.push(json!({
            "text": e.text,
            "request": p.request,
            "failed": p.failed,
            "error": p.error,
            "steps": p.steps,
            "verify": p.verify,
            "project": e.project,
            "uses": uses.get(&e.uuid).copied().unwrap_or(0),
            "level": by_uuid.get(e.uuid.as_str()).map(|s| s.level(now)).unwrap_or(1),
            "created_at": e.created_at,
        }));
    }

    let shares_refused = ledger.get_meta("shares_refused")?.and_then(|v| v.parse().ok()).unwrap_or(0);
    Ok(FromLog {
        trust: json!({"learnings": learnings, "research": research}),
        grades: json!({"correct": correct, "partial": partial, "wrong": wrong}),
        corrections: corrections.into_iter().take(LIST_LIMIT).map(|(_, v)| v).collect(),
        guidance: json!({"total": g_total, "confirmed": g_confirmed, "items": guidance}),
        procedures,
        shares_refused,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::ledger::Origin;

    fn episode(uuid: &str, text: &str, kind: Kind, project: &str) -> Episode {
        Episode { uuid: uuid.into(), ..Episode::new("me", Space::Private, kind, Some(project.into()), text) }
    }

    #[test]
    fn counts_learnings_uses_and_builds_a_graph() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        l.insert(&episode("a", "cargo needs PATH=$HOME/.cargo/bin", Kind::Environment, "app"), Origin::Local, None)
            .unwrap();
        l.insert(&episode("b", "npm ci failed behind the proxy", Kind::Failed, "app"), Origin::Local, None)
            .unwrap();
        l.insert(&episode("c", "chose SQLite for the ledger", Kind::Decision, "web"), Origin::Local, None)
            .unwrap();
        record_uses(&l, &["a".into(), "a".into(), "b".into()], "recall").unwrap();

        let s = summary(&l).unwrap();
        assert_eq!(s["totals"]["learnings"], 3);
        assert_eq!(s["totals"]["projects"], 2);
        assert_eq!(s["totals"]["kinds"]["failed"], 1);
        assert_eq!(s["reuse"]["learning_uses"], 3);
        assert_eq!(s["reuse"]["learnings_used"], 2);
        assert_eq!(s["top"][0]["text"], "cargo needs PATH=$HOME/.cargo/bin");
        assert_eq!(s["top"][0]["uses"], 2);
        let growth = s["growth"].as_array().unwrap();
        assert_eq!(growth.len(), WEEKS as usize);
        assert_eq!(growth.last().unwrap()["total"], 3);
        let nodes = s["graph"]["nodes"].as_array().unwrap();
        assert_eq!(nodes.iter().filter(|n| n["type"] == "project").count(), 2);
        assert_eq!(nodes.iter().filter(|n| n["type"] == "learning").count(), 3);
        // Every learning links to its project (no topics yet).
        assert_eq!(s["graph"]["edges"].as_array().unwrap().len(), 3);
    }
}
