//! Upkeep of learning memory, without an LLM, run in the background (after
//! each session, every hour in the app, or `cs memory maintain`):
//!
//! - **Duplicates:** near-identical learnings collapse onto the one with the
//!   lowest ID in the learning log (so every peer keeps the same one); the
//!   rest are hidden from recall and search, never deleted (team learnings
//!   are signed by their authors).
//! - **Stale:** a learning whose every mentioned file is gone from its
//!   project is marked "may be out of date".
//! - **Topics:** learnings are grouped by meaning and labelled by their
//!   commonest words.
//! - **Research:** records fetched over [`RESEARCH_KEEP_DAYS`] ago are retired
//!   in the learning log (kept, no longer offered).
//! - **Suggestions:** a lesson that keeps coming back (3+ times, 2+ sessions)
//!   is suggested as a pattern for the planner.
//!
//! Every result is written to `episode_meta`, so it can be recomputed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use rusqlite::params;
use serde::Serialize;

use crate::{search, Episode, Ledger};

/// Learnings at least this alike are the same learning.
const DUPLICATE: f32 = 0.95;
/// Learnings at least this alike share a topic (MiniLM: related learnings
/// score 0.5–0.6, unrelated ones about 0.25).
const SAME_TOPIC: f32 = 0.5;
pub const RESEARCH_KEEP_DAYS: i64 = 180;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS episode_meta (
    uuid TEXT PRIMARY KEY,
    dup_of TEXT,
    stale TEXT,
    topic TEXT
);
";

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Report {
    pub learnings: usize,
    pub duplicates: usize,
    pub stale: usize,
    pub topics: usize,
    pub research_dropped: usize,
    /// Guidance retired because the user never said it (a background agent's report did).
    pub unsaid: usize,
    /// Lessons that keep coming back: (topic, example learnings).
    pub suggestions: Vec<(String, Vec<String>)>,
}

/// Words that say nothing about a topic.
const STOP: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "when", "then", "than", "not",
    "but", "are", "was", "were", "has", "have", "had", "use", "uses", "used", "using", "its",
    "it's", "you", "your", "our", "can", "will", "why", "failed", "instead", "worked", "only",
    "also", "all", "any", "one", "two", "via", "per", "out", "too", "does", "don't", "doesn't",
    "after", "before", "because", "they", "them", "there", "here", "what", "which",
    "must", "fail", "fails", "older", "auto", "now", "new", "need", "needs", "make", "makes",
    "get", "gets", "set", "sets", "run", "runs", "add", "added", "adds", "keep", "keeps", "way",
    "work", "works", "first", "last", "each", "every", "both", "other", "same", "like", "just",
];

/// Words worth naming a topic by: start with a letter, not a flag, a
/// number, a size or a date (`--headless`, `500px`, `2026-11`).
fn topic_words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .map(|w| w.trim_matches(['-', '_']).to_lowercase())
        .filter(|w| {
            w.len() > 2
                && w.chars().next().is_some_and(|c| c.is_alphabetic())
                && w.chars().filter(|c| c.is_ascii_digit()).count() * 3 < w.len()
                && !STOP.contains(&w.as_str())
        })
        .collect()
}

/// What a learning is about, as it usually says first: up to its first
/// colon or full stop, at most a dozen words.
fn head(text: &str) -> &str {
    let end = text.find([':', '.', '\n']).unwrap_or(text.len());
    let cut = text[..end].split_whitespace().take(12).last().map_or(0, |w| {
        w.as_ptr() as usize - text.as_ptr() as usize + w.len()
    });
    &text[..cut]
}

/// A topic's name: the words its learnings share that set them apart from
/// the rest (`df` across `total_docs` documents), most telling first. Words in
/// what a learning says it's about (`heads`) count double.
fn keywords(
    group: &[&HashSet<String>],
    heads: &[HashSet<String>],
    df: &HashMap<&String, usize>,
    total_docs: usize,
    n: usize,
) -> String {
    let mut in_group: HashMap<&String, (f64, usize)> = HashMap::new();
    for (words, head) in group.iter().zip(heads) {
        for w in words.iter() {
            let entry = in_group.entry(w).or_default();
            entry.0 += if head.contains(w) { 2.0 } else { 1.0 };
            entry.1 += 1;
        }
    }
    let min_shared = 2.min(group.len());
    let total = total_docs.max(1) as f64;
    let mut scored: Vec<(&String, f64)> = in_group
        .into_iter()
        // Shared by at least two of its learnings.
        .filter(|(_, (_, shared))| *shared >= min_shared)
        .map(|(w, (k, _))| {
            let doc_freq = df.get(w).copied().unwrap_or(1).max(1) as f64;
            (w, k * (total / doc_freq).ln().max(0.1))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    scored.into_iter().take(n).map(|(w, _)| w.clone()).collect::<Vec<_>>().join(" · ")
}

/// File paths a learning mentions (`src/lib.rs`, `apps/desktop/package.json`).
pub fn mentioned_paths(text: &str) -> Vec<String> {
    const EXT: &[&str] = &[
        "rs", "ts", "tsx", "js", "jsx", "py", "go", "toml", "json", "md", "yml", "yaml", "sh",
        "swift", "kt", "java", "rb", "css", "html", "sql", "lock",
    ];
    text.split(|c: char| c.is_whitespace() || "`'\"(),;:<>[]".contains(c))
        .map(|w| w.trim_end_matches(['.', '!', '?']))
        .filter(|w| {
            !w.contains("://") && !w.starts_with('-') && !w.starts_with('~') && !w.starts_with('/')
        })
        .filter(|w| {
            w.contains('/')
                || w.rsplit_once('.')
                    .is_some_and(|(stem, ext)| !stem.is_empty() && EXT.contains(&ext))
        })
        .filter(|w| {
            w.rsplit_once('.')
                .is_some_and(|(_, ext)| EXT.contains(&ext))
        })
        .map(String::from)
        .collect()
}

/// The project folder a session ran in (from the write-back queue).
fn session_cwds(ledger: &Ledger) -> Result<HashMap<String, String>> {
    let mut stmt = ledger
        .conn()
        .prepare("SELECT id, cwd FROM sessions WHERE cwd IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn episode_sessions(ledger: &Ledger) -> Result<HashMap<String, String>> {
    let mut stmt = ledger
        .conn()
        .prepare("SELECT uuid, session_id FROM episodes WHERE session_id IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Cheap ledger watermark used to skip redundant upkeep when nothing changed.
fn ledger_stamp(ledger: &Ledger) -> Result<(String, i64)> {
    let c = ledger.conn();
    let (ep_cnt, ep_max): (i64, i64) = c.query_row(
        "SELECT COUNT(*), COALESCE(MAX(rowid), 0) FROM episodes",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (ev_cnt, ev_max): (i64, i64) = c.query_row(
        "SELECT COUNT(*), COALESCE(MAX(rowid), 0) FROM events",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((format!("{ep_cnt}:{ep_max}:{ev_cnt}:{ev_max}"), ep_cnt))
}

/// Run upkeep only when episodes or events have changed since the last run
/// (or when `episode_meta` is incomplete). Used on UI reads so opening the
/// Knowledge screen does not redo O(N²) upkeep when the ledger is unchanged.
pub fn run_if_needed(ledger: &Ledger) -> Result<bool> {
    let (stamp, ep_cnt) = ledger_stamp(ledger)?;
    let meta_cnt: i64 = ledger
        .conn()
        .query_row("SELECT COUNT(*) FROM episode_meta", [], |r| r.get(0))?;
    if meta_cnt == ep_cnt && ledger.get_meta("maintain_stamp")?.as_deref() == Some(stamp.as_str()) {
        return Ok(false);
    }
    run(ledger)?;
    Ok(true)
}

/// Run every upkeep job once.
pub fn run(ledger: &Ledger) -> Result<Report> {
    search::index_pending(ledger)?;
    let episodes: HashMap<String, Episode> = ledger
        .all(None)?
        .into_iter()
        .map(|e| (e.uuid.clone(), e))
        .collect();
    let vectors: Vec<(String, Vec<f32>)> = ledger
        .vectors()?
        .into_iter()
        .filter(|(id, _)| episodes.contains_key(id))
        .collect();
    let mut report = Report {
        learnings: episodes.len(),
        ..Default::default()
    };

    // Duplicates: same space and kind, near-identical. The one with the lowest
    // learning ID stays, so every peer with the same learnings keeps the same one.
    let mut hash_of = crate::learnlog::episode_learnings(ledger)?;
    for (id, ep) in &episodes {
        if !hash_of.contains_key(id) {
            let h = crate::learnlog::learned_episode(ledger, ep)?;
            hash_of.insert(id.clone(), h);
        }
    }
    // Partition by (space, kind) so we only compare compatible episodes, and
    // merge duplicate components via union-find rooted at the lowest learning ID.
    let mut buckets: HashMap<(&'static str, &'static str), Vec<usize>> = HashMap::new();
    for (idx, (id, _)) in vectors.iter().enumerate() {
        let ep = &episodes[id];
        buckets.entry((ep.space.as_str(), ep.kind.as_str())).or_default().push(idx);
    }
    let mut dup_of: HashMap<String, String> = HashMap::new();
    for indices in buckets.values() {
        let m = indices.len();
        if m < 2 {
            continue;
        }
        let mut parent: Vec<usize> = (0..m).collect();
        let hashes: Vec<&str> = indices
            .iter()
            .map(|&idx| hash_of[&vectors[idx].0].as_str())
            .collect();
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        for i in 0..m {
            let va = &vectors[indices[i]].1;
            for j in (i + 1)..m {
                let ra = find(&mut parent, i);
                let rb = find(&mut parent, j);
                if ra == rb {
                    continue;
                }
                if cs_core::embed::cosine(va, &vectors[indices[j]].1) < DUPLICATE {
                    continue;
                }
                if hashes[ra] <= hashes[rb] {
                    parent[rb] = ra;
                } else {
                    parent[ra] = rb;
                }
            }
        }
        for i in 0..m {
            let r = find(&mut parent, i);
            if r != i {
                dup_of.insert(vectors[indices[i]].0.clone(), vectors[indices[r]].0.clone());
            }
        }
    }
    report.duplicates = dup_of.len();

    // Stale: every file it mentions is gone from its session's project.
    let cwds = session_cwds(ledger)?;
    let sessions = episode_sessions(ledger)?;
    let mut stale: HashMap<String, String> = HashMap::new();
    for (id, e) in &episodes {
        let Some(cwd) = sessions.get(id).and_then(|s| cwds.get(s)) else {
            continue;
        };
        let root = Path::new(cwd);
        // Only paths in this project's tree tell: `apps/x.ts` says nothing
        // about a session that ran outside the repository with no `apps`.
        let paths: Vec<String> = mentioned_paths(&e.full_text())
            .into_iter()
            .filter(|p| p.split('/').next().is_some_and(|first| p.contains('/') && root.join(first).exists()))
            .collect();
        if paths.is_empty() || !root.is_dir() {
            continue;
        }
        if paths.iter().all(|p| !root.join(p).exists()) {
            stale.insert(
                id.clone(),
                format!("mentions {}, no longer in the project", paths.join(", ")),
            );
        }
    }
    report.stale = stale.len();

    // Topics: greedy grouping by meaning (duplicates aside), labelled by keywords.
    let live: Vec<&(String, Vec<f32>)> = vectors
        .iter()
        .filter(|(id, _)| !dup_of.contains_key(id))
        .collect();
    let mut groups: Vec<Vec<&String>> = Vec::new();
    let mut centres: Vec<&Vec<f32>> = Vec::new();
    for (id, v) in &live {
        match centres
            .iter()
            .position(|c| cs_core::embed::cosine(c, v) >= SAME_TOPIC)
        {
            Some(g) => groups[g].push(id),
            None => {
                centres.push(v);
                groups.push(vec![id]);
            }
        }
    }
    let mut topic_of: HashMap<String, String> = HashMap::new();
    let words: HashMap<&String, HashSet<String>> =
        live.iter().map(|(id, _)| (id, topic_words(&episodes[id].full_text()))).collect();
    let mut df: HashMap<&String, usize> = HashMap::new();
    for ws in words.values() {
        for w in ws {
            *df.entry(w).or_default() += 1;
        }
    }
    let total_docs = words.len();
    for g in &groups {
        let group_words: Vec<&HashSet<String>> = g.iter().map(|id| &words[*id]).collect();
        let heads: Vec<HashSet<String>> = g.iter().map(|id| topic_words(head(&episodes[*id].text))).collect();
        let label = keywords(&group_words, &heads, &df, total_docs, 3);
        // A topic is two or more learnings; one alone stays with its project.
        if g.len() > 1 && !label.is_empty() {
            for id in g {
                topic_of.insert((*id).clone(), label.clone());
            }
        }
        // A lesson that keeps coming back, from more than one session. Its
        // duplicates are the lesson coming back too, so they count.
        let members: HashSet<&String> = g.iter().copied().collect();
        let repeats: Vec<&String> = dup_of
            .iter()
            .filter(|(_, keep)| members.contains(keep))
            .map(|(d, _)| d)
            .collect();
        let in_sessions: HashSet<&String> = g
            .iter()
            .copied()
            .chain(repeats.iter().copied())
            .filter_map(|id| sessions.get(id))
            .collect();
        if g.len() + repeats.len() >= 3 && in_sessions.len() >= 2 {
            let texts: Vec<String> = g.iter().take(3).map(|id| episodes[*id].full_text()).collect();
            report.suggestions.push((label.clone(), texts));
        }
    }
    report.topics = groups.iter().filter(|g| g.len() > 1).count();

    // Write it all in a single SQLite transaction instead of one fsync per row.
    {
        let c = ledger.conn();
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM episode_meta", [])?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO episode_meta (uuid, dup_of, stale, topic) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for id in episodes.keys() {
                stmt.execute(params![id, dup_of.get(id), stale.get(id), topic_of.get(id)])?;
            }
        }
        tx.commit()?;
    }
    report.unsaid = retire_unsaid_guidance(ledger, &episodes, &sessions, &hash_of)?;
    // Old research is retired, not deleted: the log keeps what was known.
    crate::learnlog::migrate(ledger)?;
    let r_events = crate::learnlog::research_events(ledger)?;
    let r_states = crate::learnlog::fold(&r_events, &crate::learnlog::device(ledger)?);
    for r in crate::research::current_from_states(&r_states) {
        if r.age_days() >= RESEARCH_KEEP_DAYS {
            crate::learnlog::append(
                ledger,
                crate::learnlog::Scope::Project,
                crate::learnlog::Body::Retired {
                    learning: r.learning.clone(),
                    why: format!("fetched over {RESEARCH_KEEP_DAYS} days ago"),
                },
            )?;
            report.research_dropped += 1;
        }
    }
    let (stamp, _) = ledger_stamp(ledger)?;
    ledger.set_meta("maintain_stamp", &stamp)?;
    Ok(report)
}

/// Guidance kept before prompts were cut down to what the user typed (see
/// [`crate::guidance::typed`]) can be a sentence from a background agent's
/// report. Each guidance learning is checked once against its session's Claude
/// transcript: if its words are in a prompt but not in what the user typed
/// there, it is retired (still in the log, never offered again). Learnings with
/// no transcript, or that agents worded themselves, are left alone.
fn retire_unsaid_guidance(
    ledger: &Ledger,
    episodes: &HashMap<String, Episode>,
    sessions: &HashMap<String, String>,
    hash_of: &HashMap<String, String>,
) -> Result<usize> {
    let checked: HashSet<String> = {
        let mut stmt = ledger
            .conn()
            .prepare("SELECT k FROM meta WHERE k LIKE 'said_checked:%'")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut candidates: Vec<(&String, &Episode, &String)> = Vec::new();
    for (id, e) in episodes {
        let Some(sid) = sessions.get(id).filter(|_| e.text.starts_with(crate::guidance::PREFIX)) else {
            continue;
        };
        if checked.contains(&format!("said_checked:{id}")) {
            continue;
        }
        candidates.push((sid, e, id));
    }
    if candidates.is_empty() {
        return Ok(0);
    }
    let states = crate::learnlog::states(ledger)?;
    let mut by_session: HashMap<&String, Vec<(&Episode, String)>> = HashMap::new();
    for (sid, e, id) in candidates {
        let Some(learning) = hash_of.get(id).cloned() else { continue };
        if states.get(&learning).is_some_and(|s| s.retired.is_some()) {
            continue;
        }
        by_session.entry(sid).or_default().push((e, learning));
    }
    let mut retired = 0;
    for (sid, items) in by_session {
        let path = ledger
            .conn()
            .query_row("SELECT transcript FROM sessions WHERE id = ?1", [sid], |r| r.get::<_, Option<String>>(0))
            .ok()
            .flatten()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| crate::hooks::find_transcript(sid));
        let Some(jsonl) = path.and_then(|p| std::fs::read_to_string(p).ok()) else { continue };
        let prompts = user_prompts(&jsonl);
        let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        let raw: Vec<String> = prompts.iter().map(|p| squash(p)).collect();
        let typed: Vec<String> = prompts.iter().map(|p| squash(&crate::guidance::typed(p))).collect();
        for (e, learning) in items {
            let said = squash(e.text.strip_prefix(crate::guidance::PREFIX).unwrap_or_default());
            if raw.iter().any(|p| p.contains(&said)) && !typed.iter().any(|p| p.contains(&said)) {
                crate::learnlog::append(
                    ledger,
                    crate::learnlog::Scope::of_space(e.space),
                    crate::learnlog::Body::Retired {
                        learning,
                        why: "not said by the user: it came from a background agent's report in the prompt".into(),
                    },
                )?;
                retired += 1;
            }
            ledger.set_meta(&format!("said_checked:{}", e.uuid), "1")?;
        }
    }
    Ok(retired)
}

/// The text of every user message in a Claude Code transcript (tool results aside).
fn user_prompts(jsonl: &str) -> Vec<String> {
    jsonl
        .lines()
        .filter(|l| l.contains("\"user\""))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["type"] == "user")
        .filter_map(|v| match &v["message"]["content"] {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Array(parts) => {
                let t: Vec<&str> = parts.iter().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect();
                (!t.is_empty()).then(|| t.join("\n"))
            }
            _ => None,
        })
        .collect()
}

/// What upkeep found about each learning: (uuid → (duplicate of, why stale)).
pub type Meta = BTreeMap<String, (Option<String>, Option<String>)>;

/// Reads what the last upkeep run found.
pub fn meta(ledger: &Ledger) -> Result<Meta> {
    let mut stmt = ledger
        .conn()
        .prepare("SELECT uuid, dup_of, stale FROM episode_meta")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Origin;
    use crate::{Kind, Space};

    #[test]
    fn guidance_from_a_background_agents_report_is_retired() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("l.db")).unwrap();
        let transcript = dir.path().join("s1.jsonl");
        let lines = [
            serde_json::json!({"type": "user", "message": {"role": "user", "content": "Always write the manual test cases first."}}),
            serde_json::json!({"type": "user", "message": {"role": "user", "content": "<task-notification>\n<result>**Updates:** the manifest has no Linux entry, so Linux updates never work yet;</result>\n</task-notification>"}}),
            serde_json::json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content": "never mind"}]}}),
        ];
        std::fs::write(&transcript, lines.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n")).unwrap();
        l.queue_writeback("s1", transcript.to_str().unwrap(), dir.path().to_str().unwrap()).unwrap();
        let add = |t: &str| {
            let e = Episode::new("me", Space::Private, Kind::Decision, Some("app".into()), t);
            l.insert(&e, Origin::Local, Some("s1")).unwrap();
            e
        };
        let said = add("User guidance: Always write the manual test cases first.");
        let unsaid = add("User guidance: Updates:** the manifest has no Linux entry, so Linux updates never work yet;");
        let worded = add("User guidance (2026-11-19): test cases come before the .side file.");
        let r = run(&l).unwrap();
        assert_eq!(r.unsaid, 1);
        let hits = search::search(&l, "linux updates manifest", None, Some("app"), 5).unwrap();
        assert!(hits.iter().all(|h| h.episode.uuid != unsaid.uuid), "retired guidance is not offered");
        let hits = search::search(&l, "manual test cases first", None, Some("app"), 5).unwrap();
        assert!(hits.iter().any(|h| h.episode.uuid == said.uuid) && hits.iter().any(|h| h.episode.uuid == worded.uuid));
        // Checked once: the next run doesn't read the transcript again.
        std::fs::remove_file(&transcript).unwrap();
        assert_eq!(run(&l).unwrap().unsaid, 0);
    }

    #[test]
    fn paths_are_found_in_learnings() {
        assert_eq!(
            mentioned_paths("Run `cargo fmt` only on crates/cs-core/src/lib.rs and Cargo.toml, see https://x.dev/a.md"),
            ["crates/cs-core/src/lib.rs", "Cargo.toml"]
        );
        assert!(mentioned_paths("npm ci failed with ETIMEDOUT. Use the mirror.").is_empty());
    }

    #[test]
    fn upkeep_merges_marks_groups_and_suggests() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        let project = dir.path().join("app");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(project.join("src/main.rs"), "").unwrap();
        for s in ["s1", "s2"] {
            l.queue_writeback(s, "", &project.display().to_string())
                .unwrap();
        }
        let add = |text: &str, at: &str, session: &str| {
            let mut e = Episode::new("me", Space::Private, Kind::Failed, Some("app".into()), text);
            e.created_at = at.into();
            l.insert(&e, Origin::Local, Some(session)).unwrap();
            e.uuid
        };
        // The same lesson three times over two sessions, one a near copy.
        let a = add(
            "npm ci times out in the build sandbox; use the local npm mirror",
            "2026-01-01T00:00:00Z",
            "s1",
        );
        let b = add(
            "npm ci times out in the build sandbox, use the local npm mirror",
            "2026-02-01T00:00:00Z",
            "s2",
        );
        add("npm install hangs inside the sandbox because the registry is blocked; point npm at the mirror", "2026-03-01T00:00:00Z", "s2");
        // Mentions a file that's gone, and one that's still there.
        let gone = add(
            "Tests live in src/old_tests.rs; run them with cargo test",
            "2026-01-05T00:00:00Z",
            "s1",
        );
        let kept = add(
            "The entry point is src/main.rs",
            "2026-01-06T00:00:00Z",
            "s1",
        );

        let r = run(&l).unwrap();
        assert_eq!(r.learnings, 5);
        assert_eq!(r.duplicates, 1, "{r:?}");
        let m = meta(&l).unwrap();
        // The copy with the lowest learning ID is kept (the same choice on every peer).
        let h = |u: &str| crate::learnlog::learning_of_episode(&l, u).unwrap().unwrap();
        let (dup, keep) = if h(&a) < h(&b) { (&b, &a) } else { (&a, &b) };
        assert_eq!(m[dup].0.as_deref(), Some(keep.as_str()), "the other copy points at the kept one");
        assert!(m[keep].0.is_none());
        assert!(m[&gone].1.as_deref().unwrap().contains("src/old_tests.rs"));
        assert!(m[&kept].1.is_none());
        assert_eq!(r.suggestions.len(), 1, "{r:?}");
        assert!(
            r.suggestions[0].0.contains("npm") || r.suggestions[0].0.contains("mirror"),
            "{r:?}"
        );

        // Search hides the duplicate and flags the stale learning.
        let hits =
            search::search(&l, "npm ci timeout sandbox mirror", None, Some("app"), 5).unwrap();
        assert!(
            hits.iter().all(|h| &h.episode.uuid != dup),
            "duplicates are hidden"
        );
        let hits = search::search(&l, "where are the tests", None, Some("app"), 5).unwrap();
        let g = hits.iter().find(|h| h.episode.uuid == gone).unwrap();
        assert!(g.stale.is_some());
        // Running again gives the same answer.
        assert_eq!(run(&l).unwrap().duplicates, 1);
        // Unchanged ledger skips redundant upkeep; adding an episode triggers it again.
        assert!(!run_if_needed(&l).unwrap());
        add("A brand new lesson after upkeep", "2026-04-01T00:00:00Z", "s2");
        assert!(run_if_needed(&l).unwrap());
        assert!(!run_if_needed(&l).unwrap());
    }
}
