//! Recall: a short digest of what is known for this project and task,
//! injected into Claude's context before the first task.
//!
//! The graph query runs against a time budget. If it is slow or the stack is
//! down, the last digest cached for the project is shown instead (marked as
//! cached), so a session never waits on memory.

use std::path::PathBuf;
use std::sync::mpsc;

use anyhow::Result;

use crate::config::sanitize_id;
use crate::graphiti::Graphiti;
use crate::writeback::same_text;
use crate::{Config, Ledger, Space, search};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Fresh from the graph.
    Live,
    /// The graph was slow or down; this is the last good digest.
    Cached,
    /// No graph answer and nothing cached: local ledger only.
    LedgerOnly,
    /// The graph is turned off (the default): local search only.
    Local,
}

#[derive(Debug)]
pub struct Digest {
    pub text: String,
    pub source: Source,
    /// The facts and learnings listed, so a later digest in the same session
    /// can leave them out.
    pub shown: Vec<String>,
}

const MAX_FACTS: usize = 8;
const MAX_SHOWN_FACTS: usize = 10;
const MAX_LOCAL: usize = 6;
/// Recall is given unasked, so a task only gets learnings this alike to it.
/// On 123 real learnings the right ones scored 0.40–0.71 against the user's
/// prompts, while the best unrelated ones reached 0.36 at most.
const RECALL_LIKENESS: f32 = 0.35;
const FACTS_HEADER: &str = "Facts from the memory graph:";

/// Query the graph for `query` within the recall budget.
pub fn graph_facts(cfg: &Config, query: &str) -> Option<Vec<String>> {
    let (tx, rx) = mpsc::channel();
    let (cfg2, q) = (cfg.clone(), query.to_string());
    std::thread::spawn(move || {
        let r = Graphiti::connect(&cfg2)
            .and_then(|mut g| g.search_facts(&q, &["private", "team"], MAX_FACTS));
        let _ = tx.send(r);
    });
    rx.recv_timeout(cfg.recall_budget).ok().and_then(Result::ok)
}

fn cache_path(cfg: &Config, project: &str, scope: &str) -> PathBuf {
    cfg.cache_dir()
        .join(format!("{}-{scope}.md", sanitize_id(project)))
}

fn bullets(lines: &[String]) -> String {
    lines.iter().map(|l| format!("- {l}\n")).collect()
}

/// Keep the first of each group of facts that say the same thing (the graph
/// returns the same fact once per space, and near-copies from separate
/// episodes), and drop those already in `seen`.
pub fn distinct(items: impl IntoIterator<Item = String>, seen: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for item in items {
        let item = item.trim().to_string();
        if !item.is_empty() && !kept.iter().chain(seen).any(|k| same_text(k, &item)) {
            kept.push(item);
        }
    }
    kept
}

/// Recall is cut to this many characters, measured on the rendered text.
pub const BUDGET: usize = 1800;
/// One learning per line, at most this long.
const LINE: usize = 220;
/// How much of a proven answer is given up front.
const ANSWER: usize = 700;

/// One line of a digest, and how much it is worth keeping when over budget.
struct Item {
    section: Section,
    text: String,
    /// Higher stays longer (trust first, then relevance order).
    keep: u8,
    /// Left out to fit the budget.
    out: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Facts,
    Learnings,
    Answer,
    Research,
}

pub(crate) fn clip(s: &str, n: usize) -> String {
    let s = s.replace('\n', " ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>().trim_end())
    }
}

/// A procedure as one line that always keeps its verify command.
fn procedure_line(e: &crate::Episode) -> String {
    let full = e.full_text();
    match &e.procedure {
        Some(p) if full.chars().count() > LINE => {
            let steps = p.steps.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(" then ");
            let verify = p.verify.as_deref().map(|v| format!(" Verify with `{v}`.")).unwrap_or_default();
            format!("`{}` fails here; run {steps} instead.{verify}", p.failed)
        }
        _ => full,
    }
}

/// Build the digest. `scope` names the cache slot (`session` or `task`).
/// `seen` is what this session was already shown: a digest with anything in
/// it is a follow-up, listing only what is new (empty text when nothing is).
pub fn digest(
    cfg: &Config,
    ledger: &Ledger,
    project: &str,
    query: &str,
    scope: &str,
    seen: &[String],
) -> Result<Digest> {
    digest_for(cfg, ledger, project, query, scope, seen, None)
}

/// [`digest`] for a session, logging what it serves (so the hooks can grade it).
pub fn digest_for(
    cfg: &Config,
    ledger: &Ledger,
    project: &str,
    query: &str,
    scope: &str,
    seen: &[String],
    session: Option<&str>,
) -> Result<Digest> {
    let cache = cache_path(cfg, project, scope);
    let graph = cfg.features.on(crate::Feature::MemoryGraph);
    let (facts, source) = match graph.then(|| graph_facts(cfg, query)).flatten() {
        Some(facts) => {
            let facts = distinct(facts, &[]);
            let part = if facts.is_empty() {
                String::new()
            } else {
                format!("{FACTS_HEADER}\n{}", bullets(&facts))
            };
            let _ = std::fs::create_dir_all(cfg.cache_dir())
                .and_then(|_| std::fs::write(&cache, &part));
            (facts, Source::Live)
        }
        None if !graph => (Vec::new(), Source::Local),
        None => match std::fs::read_to_string(&cache) {
            Ok(part) => (
                part.lines()
                    .filter_map(|l| l.strip_prefix("- "))
                    .map(str::to_string)
                    .collect(),
                Source::Cached,
            ),
            Err(_) => (Vec::new(), Source::LedgerOnly),
        },
    };
    let mut facts = distinct(facts, seen);
    facts.truncate(MAX_SHOWN_FACTS);

    let now = chrono::Utc::now();
    let states = crate::learnlog::states(ledger).unwrap_or_default();
    let mut items: Vec<Item> = facts
        .iter()
        .map(|f| Item { section: Section::Facts, text: clip(f, LINE), keep: 2, out: false })
        .collect();
    // Learnings and research behind each item, served only if it is kept.
    let mut served: Vec<(usize, String, &'static str, String)> = Vec::new();
    let mut shown_of: Vec<(usize, String)> = Vec::new();
    let mut shown: Vec<String> = Vec::new();
    let mut used: Vec<(usize, String)> = Vec::new();

    // What matches the task first (local search), then the newest for the project.
    let mut candidates: Vec<(crate::Episode, bool)> = Vec::new();
    if query.trim() != project {
        // Search needs the built-in model; without it, recent learnings still show.
        if let Ok(hits) = search::search(ledger, query, None, Some(project), MAX_LOCAL) {
            let task = scope == "task";
            candidates.extend(
                hits.into_iter()
                    .filter(|h| !task || h.likeness >= RECALL_LIKENESS)
                    .map(|h| (h.episode, h.older || h.stale.is_some())),
            );
        }
    }
    // At the start the newest learnings fill in; for a task only what matches
    // it does, plus the user's standing guidance (it applies to every task).
    let task = scope == "task" && query.trim() != project;
    for e in ledger.recent_for_project(project, MAX_LOCAL)? {
        if task && !e.text.starts_with(crate::guidance::PREFIX) {
            continue;
        }
        if !candidates.iter().any(|(c, _)| c.uuid == e.uuid) {
            candidates.push((e, false));
        }
    }
    // How the user wants things done comes first (stable: best match first within each group).
    candidates.sort_by_key(|(e, _)| !e.text.starts_with(crate::guidance::PREFIX));
    let mut rows = 0;
    for (e, older) in candidates {
        if rows >= MAX_LOCAL {
            break;
        }
        if seen.iter().chain(&shown).any(|k| same_text(k, &e.text)) {
            continue;
        }
        let learning = crate::learnlog::learning_of_episode(ledger, &e.uuid).ok().flatten();
        let st = learning.as_ref().and_then(|l| states.get(l));
        let level = st.map(|s| s.level(now)).unwrap_or(1);
        // Graded wrong and not proven since, retired or replaced: not recalled at all.
        if level == 0 || st.is_some_and(|s| !s.current()) {
            continue;
        }
        let guidance = e.text.starts_with(crate::guidance::PREFIX);
        let confirmed = st.is_some_and(|s| s.grades.iter().any(|g| g.1 == crate::learnlog::Grade::Correct));
        let who = if e.space == Space::Team {
            format!("team, {}", e.author)
        } else {
            "private".into()
        };
        let older = if older { "; older" } else { "" };
        let via = e
            .agent
            .as_deref()
            .map(|a| format!("; via {a}"))
            .unwrap_or_default();
        let trust = match (guidance, confirmed, level) {
            (true, false, _) => "; unconfirmed".to_string(),
            (_, _, l) if l >= 2 => format!("; L{l}"),
            _ => String::new(),
        };
        let body = if e.kind == crate::Kind::Procedure { procedure_line(&e) } else { e.full_text() };
        let keep = match (guidance, confirmed, level) {
            (true, true, _) => 5,
            (true, false, _) => 3,
            (_, _, l) if l >= 2 => 4,
            _ => 1,
        };
        items.push(Item {
            section: Section::Learnings,
            text: clip(&format!("[{}; {who}{via}{older}{trust}] {body}", e.kind.as_str()), LINE),
            keep,
            out: false,
        });
        let i = items.len() - 1;
        if let Some(l) = learning {
            served.push((i, l, "recall", String::new()));
        }
        used.push((i, e.uuid.clone()));
        shown_of.push((i, e.text.clone()));
        shown.push(e.text);
        rows += 1;
    }

    // Research done before on this task: a proven answer is given up front, so
    // the agent needn't look it up; anything else is offered in one line.
    if query.trim() != project
        && let Ok(found) = crate::research::search(ledger, query, Some(project), 0.6, 2)
    {
        let fresh: Vec<_> = found.into_iter().filter(|h| !seen.iter().chain(&shown).any(|k| k == &h.research.learning)).collect();
        for h in fresh.into_iter().filter(|h| h.level > 0) {
            let r = &h.research;
            let url = r.sources.first().map(|u| format!(" Source: {u}")).unwrap_or_default();
            let replaced = h.replaced.as_deref().map(|l| format!(" (It {l}.)")).unwrap_or_default();
            if h.trusted() && h.sim >= crate::research::SAME_QUESTION {
                let body: String = clip(&r.conclusion, ANSWER);
                items.push(Item {
                    section: Section::Answer,
                    text: format!("Researched {} ({}), \"{}\": {body}{url}{replaced}", r.date(), h.trust_label(), clip(&r.question, 120)),
                    keep: 6,
                    out: false,
                });
                served.push((items.len() - 1, r.learning.clone(), "answer", query.to_string()));
            } else {
                items.push(Item {
                    section: Section::Research,
                    text: format!("({}, {}) \"{}\": {}{url}{replaced}", r.date(), h.trust_label(), clip(&r.question, 100), clip(&r.conclusion, 160)),
                    keep: 2,
                    out: false,
                });
                served.push((items.len() - 1, r.learning.clone(), "recall", query.to_string()));
            }
            shown_of.push((items.len() - 1, r.learning.clone()));
            shown.push(r.learning.clone());
        }
    }

    let note = match source {
        Source::Live | Source::Local => "",
        Source::Cached => " (graph slow or offline: showing cached digest)",
        Source::LedgerOnly => " (graph offline: local ledger only)",
    };
    let follow_up = !seen.is_empty();
    // Over budget: leave out the least trusted items (the latest first among equals) until it fits.
    let mut dropped = false;
    loop {
        let text = render(project, note, follow_up, &items, dropped);
        if text.chars().count() <= BUDGET {
            break;
        }
        let Some(worst) = (0..items.len()).rev().filter(|&i| !items[i].out).min_by_key(|&i| items[i].keep) else { break };
        items[worst].out = true;
        dropped = true;
    }
    let mut text = render(project, note, follow_up, &items, dropped);
    if text.chars().count() > BUDGET {
        text = format!("{}…", text.chars().take(BUDGET - 1).collect::<String>());
    }
    // Only what made it in counts as shown and served.
    let kept = |i: usize| !items[i].out;
    let mut shown: Vec<String> = facts.iter().zip(&items).filter(|(_, i)| !i.out).map(|(f, _)| f.clone()).collect();
    shown.extend(shown_of.into_iter().filter(|(i, _)| kept(*i)).map(|(_, s)| s));
    for (i, learning, mode, q) in served {
        if !kept(i) {
            continue;
        }
        if mode == "recall" && q.is_empty() {
            let _ = crate::learnlog::append(
                ledger,
                crate::learnlog::Scope::Project,
                crate::learnlog::Body::Served { learning, session: session.map(String::from), mode: mode.into(), query: None },
            );
        } else {
            let _ = crate::research::record_use(ledger, &learning, session, &q, mode);
        }
    }
    // Counted for the Knowledge screen: learnings put to use.
    let uuids: Vec<String> = used.into_iter().filter(|(i, _)| kept(*i)).map(|(_, u)| u).collect();
    let _ = crate::knowledge::record_uses(ledger, &uuids, "recall");
    cs_core::telemetry::record(cs_core::telemetry::Event::RecallServed { learnings: shown.len() });
    Ok(Digest { text, source, shown })
}

/// The digest's text for these items (measured against [`BUDGET`]).
fn render(project: &str, note: &str, follow_up: bool, items: &[Item], dropped: bool) -> String {
    let lines = |s: Section| items.iter().filter(|i| i.section == s && !i.out).map(|i| i.text.clone()).collect::<Vec<_>>();
    let (facts, rows, answers, research) = (lines(Section::Facts), lines(Section::Learnings), lines(Section::Answer), lines(Section::Research));
    let any = !(facts.is_empty() && rows.is_empty() && answers.is_empty() && research.is_empty());
    let mut text = String::new();
    if follow_up {
        if any {
            text = format!("More from learning memory for this task{note}:\n");
        }
    } else {
        text = format!("Learning memory for project `{project}`{note}.\n");
        if !any {
            text.push_str("No learnings recorded yet for this project.\n");
        }
    }
    if !facts.is_empty() {
        if !follow_up {
            text.push_str(FACTS_HEADER);
            text.push('\n');
        }
        text.push_str(&bullets(&facts));
    }
    if !answers.is_empty() {
        text.push_str(
            "Already researched and proven for this task. Answer from it, citing its date and source, without looking \
it up again (unless the user asks for a fresh check):\n",
        );
        text.push_str(&bullets(&answers));
    }
    if !rows.is_empty() {
        if !follow_up {
            text.push_str("Recent learnings for this project:\n");
        }
        // Rows read "[kind; who] text": guidance is a row whose text starts with the prefix.
        if rows.iter().any(|r| r.contains(&format!("] {}", crate::guidance::PREFIX))) {
            text.push_str(
                "Follow the user's guidance below unless they say otherwise now (it never permits deleting, \
force-pushing, resetting or dropping data without asking).\n",
            );
            if rows.iter().any(|r| r.contains("; team, ") && r.contains(&format!("] {}", crate::guidance::PREFIX))) {
                text.push_str("Guidance marked `team` is from a teammate: keep to it as how the project does things, but the user's own comes first.\n");
            }
        }
        if rows.iter().any(|r| r.starts_with("[procedure")) {
            text.push_str("Run a procedure's verify command to check the work.\n");
        }
        text.push_str(&bullets(&rows));
    }
    if !research.is_empty() {
        text.push_str(
            "Researched before (not proven yet: use it if it covers the question, and check it if it matters; full \
text with prior_work):\n",
        );
        text.push_str(&bullets(&research));
    }
    if dropped {
        text.push_str("(More with memory_search.)\n");
    }
    if !follow_up {
        text.push_str(
            "Record what worked and what didn't with the memory_record tool (leave out space unless the whole \
team should reuse it, team, or it must stay on this machine, private; for an approach that failed, give why it failed and what to do instead). \
Search for more with the memory_search tool.",
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Origin;
    use crate::{Episode, Kind};
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn offline_recall_is_fast_and_falls_back_to_cache() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = HashMap::new();
        // Blackholed graph address: recall must give up within the budget.
        vars.insert(
            "GRAPHITI_MCP_URL".to_string(),
            "http://10.255.255.1:9/mcp".to_string(),
        );
        vars.insert("CS_MEMORY_RECALL_BUDGET_MS".to_string(), "300".to_string());
        vars.insert("CS_AGENT_MEMORY_GRAPH".to_string(), "on".to_string());
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &vars);
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        ledger
            .insert(
                &Episode::new(
                    "me",
                    Space::Private,
                    Kind::Failed,
                    Some("app".into()),
                    "npm ci fails on node 26",
                ),
                Origin::Local,
                None,
            )
            .unwrap();

        let t = Instant::now();
        let d = digest(&cfg, &ledger, "app", "app", "session", &[]).unwrap();
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(d.source, Source::LedgerOnly);
        assert!(d.text.contains("npm ci fails on node 26"));

        std::fs::create_dir_all(cfg.cache_dir()).unwrap();
        std::fs::write(
            cache_path(&cfg, "app", "session"),
            "Facts from the memory graph:\n- cached fact\n",
        )
        .unwrap();
        let d = digest(&cfg, &ledger, "app", "app", "session", &[]).unwrap();
        assert_eq!(d.source, Source::Cached);
        assert!(d.text.contains("cached fact") && d.text.contains("cached digest"));
    }

    #[test]
    fn with_the_graph_off_recall_finds_what_matches_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &HashMap::new());
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        let add = |text: &str, at: &str| {
            let mut e = Episode::new("me", Space::Private, Kind::Worked, Some("app".into()), text);
            e.created_at = at.into();
            ledger.insert(&e, Origin::Local, None).unwrap();
        };
        add("Android builds need NDK 27", "2026-01-01T00:00:00Z");
        for i in 0..8 {
            add(
                &format!("unrelated note number {i} about tabs"),
                &format!("2026-02-0{}T00:00:00Z", i + 1),
            );
        }
        let t = Instant::now();
        let d = digest(
            &cfg,
            &ledger,
            "app",
            "set up the android toolchain",
            "task",
            &[],
        )
        .unwrap();
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(d.source, Source::Local);
        assert!(!d.text.contains("graph"), "{}", d.text);
        // The old but relevant learning beats the newer, unrelated ones.
        assert!(d.text.contains("NDK 27"), "{}", d.text);
    }

    #[test]
    fn digests_drop_repeats_and_follow_ups_list_only_new_facts() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = HashMap::new();
        vars.insert(
            "GRAPHITI_MCP_URL".to_string(),
            "http://10.255.255.1:9/mcp".to_string(),
        );
        vars.insert("CS_MEMORY_RECALL_BUDGET_MS".to_string(), "200".to_string());
        vars.insert("CS_AGENT_MEMORY_GRAPH".to_string(), "on".to_string());
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &vars);
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        std::fs::create_dir_all(cfg.cache_dir()).unwrap();
        let facts = "Facts from the memory graph:\n- make app needs the deps target\n\
- make app needs the deps target\n- Make app needs the deps target.\n- gen/ is a build artifact\n";
        std::fs::write(cache_path(&cfg, "app", "session"), facts).unwrap();
        std::fs::write(
            cache_path(&cfg, "app", "task"),
            format!("{facts}- tests run with make check\n"),
        )
        .unwrap();

        let start = digest(&cfg, &ledger, "app", "app", "session", &[]).unwrap();
        assert_eq!(start.text.matches("deps target").count(), 1);
        assert_eq!(
            start.shown,
            ["make app needs the deps target", "gen/ is a build artifact"]
        );
        assert!(start.text.contains("memory_search"));

        let next = digest(&cfg, &ledger, "app", "build", "task", &start.shown).unwrap();
        assert_eq!(next.shown, ["tests run with make check"]);
        assert!(!next.text.contains("deps target") && !next.text.contains("memory_record"));
        assert!(next.text.contains("- tests run with make check"));

        let all: Vec<String> = start.shown.iter().chain(&next.shown).cloned().collect();
        let none = digest(&cfg, &ledger, "app", "build", "task", &all).unwrap();
        assert!(none.text.is_empty() && none.shown.is_empty());
    }

    #[test]
    fn recall_fits_the_budget_dropping_the_least_trusted_first() {
        let dir = tempfile::tempdir().unwrap();
        // With the graph on (and offline), cached graph facts fill the digest too.
        let mut vars = HashMap::new();
        vars.insert("GRAPHITI_MCP_URL".to_string(), "http://10.255.255.1:9/mcp".to_string());
        vars.insert("CS_MEMORY_RECALL_BUDGET_MS".to_string(), "200".to_string());
        vars.insert("CS_AGENT_MEMORY_GRAPH".to_string(), "on".to_string());
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &vars);
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        std::fs::create_dir_all(cfg.cache_dir()).unwrap();
        let facts: String = (0..8)
            .map(|i| format!("- graph fact {i}: {}\n", (0..30).map(|j| format!("f{i}y{j}")).collect::<Vec<_>>().join(" ")))
            .collect();
        std::fs::write(cache_path(&cfg, "app", "task"), format!("Facts from the memory graph:\n{facts}")).unwrap();
        let add = |text: &str| {
            let e = Episode::new("me", Space::Private, Kind::Worked, Some("app".into()), text);
            ledger.insert(&e, Origin::Local, None).unwrap();
            crate::learnlog::learning_of_episode(&ledger, &e.uuid).unwrap().unwrap()
        };
        // Long and distinct (near-copies would be dropped as repeats, not for the budget).
        let long = |k: usize| (0..60).map(|j| format!("w{k}x{j}")).collect::<Vec<_>>().join(" ");
        let guidance = add(&format!("User guidance: Always run the android build with the release profile. {}", long(1)));
        crate::research::grade(&ledger, &guidance, crate::learnlog::Grade::Correct, "the user said it again", None).unwrap();
        let wrong = add(&format!("The android build needs NDK 25 from the old mirror. {}", long(2)));
        crate::research::grade(&ledger, &wrong, crate::learnlog::Grade::Wrong, "the user said: wrong", None).unwrap();
        let proven = add(&format!("The android build signs with the debug keystore in android/keys. {}", long(3)));
        for s in ["a", "b", "c"] {
            crate::research::grade(&ledger, &proven, crate::learnlog::Grade::Correct, "gradle build passed", Some(s)).unwrap();
        }
        for i in 0..4 {
            add(&format!("android build note {i}: gradle caches live in ~/.gradle {}", long(10 + i)));
        }
        let d = digest(&cfg, &ledger, "app", "set up the android build", "task", &[]).unwrap();
        let n = d.text.chars().count();
        assert!(n <= BUDGET, "{n} chars");
        assert!(d.text.contains("Always run the android build"), "confirmed guidance stays: {}", d.text);
        assert!(!d.text.contains("NDK 25"), "a learning graded wrong isn't recalled");
        assert!(d.text.contains("[worked; private; L2] The android build signs"), "proven stays: {}", d.text);
        assert!(d.text.contains("(More with memory_search.)"), "unproven notes were dropped to fit: {n}\n{}", d.text);
        assert!(d.text.matches("android build note").count() < 3, "unproven notes go before graph facts");
        assert!(d.text.lines().filter(|l| l.starts_with("- ")).all(|l| l.chars().count() <= LINE + 2), "one line per learning");
        // Only what was kept counts as shown.
        assert!(d.shown.iter().all(|t| d.text.contains(&t.chars().take(30).collect::<String>())), "{:?}", d.shown);
    }

    #[test]
    fn proven_research_is_given_up_front_with_its_date_and_source() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &HashMap::new());
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        let r = crate::research::Research {
            id: "s:1".into(),
            session: "s".into(),
            project: Some("app".into()),
            question: "What is the minimum Rust version for the latest iroh crate?".into(),
            queries: vec!["iroh crate msrv".into()],
            sources: vec!["https://crates.io/crates/iroh".into()],
            conclusion: "The latest iroh release is 1.4.1 and its rust-version (MSRV) is 1.91, per crates.io.".into(),
            created_at: chrono::Utc::now().to_rfc3339(),
            fetched_at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
            learning: String::new(),
        };
        crate::research::store(&ledger, &[r]).unwrap();
        let q = "app: what's the minimum rust version the newest iroh crate needs?";
        // Unproven: one line, offered.
        let d = digest_for(&cfg, &ledger, "app", q, "task", &[], Some("s1")).unwrap();
        assert!(d.text.contains("Researched before (not proven yet") && d.text.contains("https://crates.io/crates/iroh"), "{}", d.text);
        let learning = crate::research::current(&ledger).unwrap()[0].0.learning.clone();
        for s in ["a", "b", "c"] {
            crate::research::grade(&ledger, &learning, crate::learnlog::Grade::Correct, "cargo build passed", Some(s)).unwrap();
        }
        // Proven: the answer itself, dated, with its source, and logged as served.
        let d = digest_for(&cfg, &ledger, "app", q, "task", &[], Some("s2")).unwrap();
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        assert!(d.text.contains("Already researched and proven") && d.text.contains("MSRV) is 1.91"), "{}", d.text);
        assert!(d.text.contains(&format!("Researched {today}")) && d.text.contains("Source: https://crates.io/crates/iroh"));
        let served = crate::grading::served_since(&ledger, "s2", "2000-01-01T00:00:00Z").unwrap();
        assert!(served.iter().any(|(l, w, _)| l == &learning && *w == crate::grading::What::Research));
    }
}
