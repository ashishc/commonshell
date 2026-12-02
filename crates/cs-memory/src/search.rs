//! Local search over learnings: no LLM, no network, no Docker. Each episode is
//! embedded with the model built into Commonshell (MiniLM, `cs_core::embed`)
//! and indexed for full text; a query ranks both ways and the two rankings
//! are merged (reciprocal rank fusion), with a nudge for the current project.
//!
//! Newer wins: when a later learning says nearly the same thing as an earlier
//! one (say "we use Node 20", then "we moved to Node 22"), the earlier one is
//! marked `older` and ranked after it, so readers see the current state first
//! and can still see what changed.

use std::collections::HashMap;

use anyhow::Result;

use crate::{Episode, Ledger, Space};

/// Rank constant for reciprocal-rank fusion.
const K: f32 = 60.0;
const CANDIDATES: usize = 50;
/// Episodes at least this similar are about the same thing.
const SAME_TOPIC: f32 = 0.82;
/// Below this likeness to the query, a learning is unrelated and isn't returned
/// unless it holds every word of the query. MiniLM puts terse but right answers
/// as low as 0.21 (the 20-question test below) and unrelated best matches on
/// real learnings up to 0.36, so this only drops what is plainly unrelated.
const MIN_LIKENESS: f32 = 0.2;
const EMBED_BATCH: usize = 32;

#[derive(Debug, Clone)]
pub struct Hit {
    pub episode: Episode,
    pub score: f32,
    /// A newer learning on the same topic exists (and ranks above this one).
    pub older: bool,
    /// Upkeep found it may be out of date, and why (`maintain`).
    pub stale: Option<String>,
    /// How alike its meaning is to the query (cosine, MiniLM).
    pub likeness: f32,
    /// How well it answers the query, from the reranker (see
    /// [`cs_core::rerank::RELEVANT`]); `None` when the reranker is unavailable.
    pub relevance: Option<f32>,
}

/// Embed and index any episodes that aren't yet. Cheap when nothing is new.
pub fn index_pending(ledger: &Ledger) -> Result<usize> {
    let pending = ledger.unindexed()?;
    if pending.is_empty() {
        return Ok(0);
    }
    let model = cs_core::embed::embedder()?;
    for batch in pending.chunks(EMBED_BATCH) {
        let texts: Vec<String> = batch.iter().map(Episode::full_text).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        for (e, v) in batch.iter().zip(model.embed(&refs)?) {
            ledger.index(e, &v)?;
        }
    }
    Ok(pending.len())
}

/// The learnings that best match `query`, best first. `project` (if any)
/// ranks that project's learnings, and those for no project, a little higher.
pub fn search(
    ledger: &Ledger,
    query: &str,
    space: Option<Space>,
    project: Option<&str>,
    limit: usize,
) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    index_pending(ledger)?;
    let vectors: HashMap<String, Vec<f32>> = ledger.vectors()?.into_iter().collect();
    let q = cs_core::embed::embed(query)?;

    let mut score: HashMap<String, f32> = HashMap::new();
    let mut sem: Vec<(&String, f32)> = vectors
        .iter()
        .map(|(id, v)| (id, cs_core::embed::cosine(&q, v)))
        .collect();
    sem.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (rank, (id, _)) in sem.iter().take(CANDIDATES).enumerate() {
        *score.entry((*id).clone()).or_default() += 1.0 / (K + rank as f32 + 1.0);
    }
    for (rank, id) in ledger.fts(query, CANDIDATES)?.into_iter().enumerate() {
        *score.entry(id).or_default() += 1.0 / (K + rank as f32 + 1.0);
    }
    // Ranking alone always fills `limit`; keep only what is like the query or
    // holds all of its words, so an unrelated question finds nothing.
    let likeness: HashMap<String, f32> = sem.iter().map(|(id, c)| ((*id).clone(), *c)).collect();
    let mut related: std::collections::HashSet<String> =
        sem.iter().take_while(|(_, c)| *c >= MIN_LIKENESS).map(|(id, _)| (*id).clone()).collect();
    related.extend(ledger.fts_all(query, CANDIDATES)?);
    score.retain(|id, _| related.contains(id));

    // Upkeep's findings: duplicates are hidden, stale ones flagged.
    let meta = crate::maintain::meta(ledger).unwrap_or_default();
    let states = crate::learnlog::states(ledger).unwrap_or_default();
    let here = project.map(|p| crate::projects::same(ledger, p)).transpose()?;
    let mut hits = Vec::new();
    for (id, s) in score {
        let Some(e) = ledger.get(&id)? else { continue };
        // Retired learnings (not said by the user, say) are never offered;
        // replaced ones rank as older.
        let st = crate::learnlog::learning_of_episode(ledger, &id)?.and_then(|l| states.get(&l));
        if st.is_some_and(|st| st.retired.is_some()) {
            continue;
        }
        let replaced = st.is_some_and(|st| st.superseded_by.is_some());
        if space.is_some_and(|sp| sp != e.space) {
            continue;
        }
        let local = match (&here, &e.project) {
            (Some(names), Some(ep)) => names.contains(ep),
            (Some(_), None) => true,
            (None, _) => false,
        };
        let s = if local { s + 0.5 / (K + 1.0) } else { s };
        let (dup, stale) = meta.get(&e.uuid).cloned().unwrap_or_default();
        if dup.is_some() {
            continue;
        }
        hits.push(Hit {
            episode: e,
            score: if replaced { s * 0.5 } else { s },
            older: replaced,
            stale,
            likeness: likeness.get(&id).copied().unwrap_or(0.0),
            relevance: None,
        });
    }

    // Newer wins: an episode with a later, near-identical one is older.
    let newer_same_topic = |e: &Episode| -> bool {
        let Some(v) = vectors.get(&e.uuid) else {
            return false;
        };
        vectors.iter().any(|(other, w)| {
            other != &e.uuid
                && cs_core::embed::cosine(v, w) >= SAME_TOPIC
                && ledger
                    .get(other)
                    .ok()
                    .flatten()
                    .is_some_and(|o| o.created_at > e.created_at && o.space == e.space)
        })
    };
    for h in &mut hits {
        if !h.older && newer_same_topic(&h.episode) {
            h.older = true;
            h.score *= 0.5;
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.episode.created_at.cmp(&a.episode.created_at))
    });
    rerank(query, &mut hits);
    hits.truncate(limit);
    Ok(hits)
}

/// The fused list's best this many are reranked; the rest keep their order after them.
const RERANK_TOP: usize = 20;
/// A learning a newer one on the same topic replaced ranks this much lower.
const OLDER_PENALTY: f32 = 3.0;

/// Reorder the best of `hits` by how well each answers `query` (a cross-encoder
/// reads both together: right answer first 88–94% of the time on real prompts,
/// against 74–76% for the fused list). Without the model, the order stays.
fn rerank(query: &str, hits: &mut Vec<Hit>) {
    let n = hits.len().min(RERANK_TOP);
    if n == 0 {
        return;
    }
    let texts: Vec<String> = hits[..n].iter().map(|h| h.episode.full_text()).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let Ok(scores) = cs_core::rerank::score(query, &refs) else {
        return;
    };
    for (h, s) in hits[..n].iter_mut().zip(scores) {
        h.relevance = Some(s);
    }
    let key = |h: &Hit| h.relevance.map(|r| if h.older { r - OLDER_PENALTY } else { r });
    hits[..n].sort_by(|a, b| key(b).unwrap_or(f32::MIN).total_cmp(&key(a).unwrap_or(f32::MIN)));
}

/// Stored failures and environment facts that explain `text` (an error, or a
/// command about to run), best first: only those the reranker finds about it.
pub fn known_failures(ledger: &Ledger, text: &str, project: Option<&str>, limit: usize) -> Result<Vec<Hit>> {
    let hits = search(ledger, text, None, project, RERANK_TOP)?;
    Ok(hits
        .into_iter()
        .filter(|h| matches!(h.episode.kind, crate::Kind::Failed | crate::Kind::Environment))
        .filter(|h| !h.older && h.relevance.is_some_and(|r| r >= cs_core::rerank::RELEVANT))
        .take(limit)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Origin;
    use crate::{Kind, Reason};

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        (dir, l)
    }

    fn add(l: &Ledger, kind: Kind, project: &str, text: &str, at: &str) -> Episode {
        let mut e = Episode::new("me", Space::Private, kind, Some(project.into()), text);
        e.created_at = at.into();
        l.insert(&e, Origin::Local, None).unwrap();
        e
    }

    /// A realistic set of learnings, and questions a session might ask, each
    /// with the learning that answers it (worded differently on purpose).
    #[test]
    fn finds_the_learning_that_answers_the_question() {
        let (_d, l) = ledger();
        let learnings = [
            "Run cs-core tests with --release; the embedding model is too slow unoptimised",
            "Never run cargo fmt on cs-core; rustfmt only the touched files with max_width=120",
            "The desktop app loads its UI from Vite on port 1420 in dev builds",
            "Android builds need NDK 27 and JAVA_HOME pointing at the Android Studio JBR",
            "iroh relays are off in tests so devices talk over direct addresses",
            "Selenium type with an empty string doesn't fire React onChange; type a space instead",
            "Postgres migrations must be reversible; add a down migration for every up",
            "The payments service retries webhooks three times with exponential backoff",
            "Use pnpm, not npm, in the web monorepo; npm breaks the workspace links",
            "Docker builds on M1 need --platform linux/amd64 for the legacy image",
            "Sign macOS builds with the Developer ID certificate, then notarize with notarytool",
            "Release notes live in CHANGELOG.md and are generated by git-cliff",
            "Feature flags are read from LaunchDarkly at startup, cached for 5 minutes",
            "The staging database is reset every Sunday night at 02:00 UTC",
            "Use the local npm mirror; the build sandbox blocks port 443",
            "Tauri IPC commands must return Result<Value, String>",
            "The QR code for pairing is rendered black on white so any camera reads it",
            "Rate limits on the public API are 100 requests per minute per key",
            "Prefer sqlite WAL mode so hooks and the worker can write at once",
            "The phone app reaches the Mac only through the paired iroh endpoint",
        ];
        let ids: Vec<String> = learnings
            .iter()
            .enumerate()
            .map(|(i, t)| {
                add(
                    &l,
                    Kind::Worked,
                    "app",
                    t,
                    &format!("2026-01-{:02}T00:00:00Z", i + 1),
                )
                .uuid
            })
            .collect();
        let questions = [
            ("tests for the core crate are very slow", 0),
            ("can I format the whole core crate?", 1),
            ("which port does the dev UI use", 2),
            ("android toolchain setup", 3),
            (
                "why can't my test devices reach each other through a relay",
                4,
            ),
            ("clearing a text field in a browser test does nothing", 5),
            ("how do I roll back a schema change", 6),
            ("what happens when a webhook delivery fails", 7),
            ("which package manager for the frontend repo", 8),
            ("container image won't build on apple silicon", 9),
            ("how to code sign and notarize the mac app", 10),
            ("where do I write release notes", 11),
            ("how long until a flag change takes effect", 12),
            ("my staging data disappeared", 13),
            ("npm install fails with a network error in CI", 14),
            ("what should a tauri command return", 15),
            ("the camera can't read the pairing code", 16),
            ("we get 429 too many requests from the api", 17),
            ("database is locked errors from hooks", 18),
            ("how does the phone connect to the desktop", 19),
        ];
        let mut top1 = 0;
        let mut top3 = 0;
        for (q, want) in questions {
            let hits = search(&l, q, None, Some("app"), 3).unwrap();
            let rank = hits.iter().position(|h| h.episode.uuid == ids[want]);
            top1 += usize::from(rank == Some(0));
            top3 += usize::from(rank.is_some());
            if rank.is_none() {
                eprintln!(
                    "missed: {q:?} → {:?}",
                    hits.first().map(|h| &h.episode.text)
                );
            }
        }
        eprintln!("top-1 {top1}/20, top-3 {top3}/20");
        assert!(top3 >= 18, "top-3 recall {top3}/20");
        assert!(top1 >= 15, "top-1 recall {top1}/20");
    }

    #[test]
    fn an_unrelated_question_finds_nothing() {
        let (_d, l) = ledger();
        add(&l, Kind::Worked, "app", "Run the core crate tests with cargo nextest, it is much faster", "2026-01-01T00:00:00Z");
        add(&l, Kind::Decision, "app", "The phone app reaches the Mac only through the paired iroh endpoint", "2026-01-02T00:00:00Z");
        assert!(search(&l, "chocolate cake recipe", None, Some("app"), 5).unwrap().is_empty());
        // Every word present still finds it, however unlike the wording is.
        assert_eq!(search(&l, "iroh endpoint", None, Some("app"), 5).unwrap().len(), 1);
    }

    #[test]
    fn newer_learning_on_the_same_topic_ranks_first() {
        let (_d, l) = ledger();
        let old = add(
            &l,
            Kind::Decision,
            "app",
            "The web app builds with Node 20",
            "2026-01-01T00:00:00Z",
        );
        let new = add(
            &l,
            Kind::Decision,
            "app",
            "The web app now builds with Node 22",
            "2026-03-01T00:00:00Z",
        );
        add(
            &l,
            Kind::Worked,
            "app",
            "Deploys go out on Tuesdays",
            "2026-02-01T00:00:00Z",
        );
        let hits = search(
            &l,
            "which node version do we build with",
            None,
            Some("app"),
            3,
        )
        .unwrap();
        assert_eq!(hits[0].episode.uuid, new.uuid);
        assert!(!hits[0].older);
        let o = hits.iter().find(|h| h.episode.uuid == old.uuid).unwrap();
        assert!(o.older);
    }

    #[test]
    fn failures_are_found_by_their_reason_and_spaces_filter() {
        let (_d, l) = ledger();
        let e = Episode::new(
            "me",
            Space::Team,
            Kind::Failed,
            None,
            "npm install inside the build sandbox",
        )
        .with_reason(Reason::new(
            Some("the sandbox blocks port 443"),
            Some("use the local mirror"),
        ));
        l.insert(&e, Origin::Local, None).unwrap();
        add(
            &l,
            Kind::Worked,
            "app",
            "unrelated private note about tabs",
            "2026-01-01T00:00:00Z",
        );
        let hits = search(&l, "port 443 blocked", None, None, 5).unwrap();
        assert_eq!(hits[0].episode.uuid, e.uuid);
        assert!(
            search(&l, "port 443 blocked", Some(Space::Private), None, 5)
                .unwrap()
                .iter()
                .all(|h| h.episode.uuid != e.uuid)
        );
        // Indexing is lazy and done once.
        assert_eq!(index_pending(&l).unwrap(), 0);
        assert!(search(&l, "   ", None, None, 5).unwrap().is_empty());
    }
}
