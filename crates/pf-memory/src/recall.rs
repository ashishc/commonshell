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
use crate::{Config, Ledger, Space};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Fresh from the graph.
    Live,
    /// The graph was slow or down; this is the last good digest.
    Cached,
    /// No graph answer and nothing cached: local ledger only.
    LedgerOnly,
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
const MAX_CHARS: usize = 2200;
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
    let cache = cache_path(cfg, project, scope);
    let (facts, source) = match graph_facts(cfg, query) {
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

    let mut shown = facts.clone();
    let mut rows = Vec::new();
    for e in ledger.recent_for_project(project, MAX_LOCAL)? {
        if seen.iter().chain(&shown).any(|k| same_text(k, &e.text)) {
            continue;
        }
        let who = if e.space == Space::Team {
            format!("team, {}", e.author)
        } else {
            "private".into()
        };
        rows.push(format!("[{}; {who}] {}", e.kind.as_str(), e.text));
        shown.push(e.text);
    }

    let note = match source {
        Source::Live => "",
        Source::Cached => " (graph slow or offline: showing cached digest)",
        Source::LedgerOnly => " (graph offline: local ledger only)",
    };
    let follow_up = !seen.is_empty();
    let mut text = String::new();
    if follow_up {
        if !shown.is_empty() {
            text = format!("More from learning memory for this task{note}:\n");
        }
    } else {
        text = format!("Learning memory for project `{project}`{note}.\n");
        if shown.is_empty() {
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
    if !rows.is_empty() {
        if !follow_up {
            text.push_str("Recent learnings for this project:\n");
        }
        text.push_str(&bullets(&rows));
    }
    if !follow_up {
        text.push_str(
            "Record what worked and what didn't with the memory_record tool (space: private by default, team only \
for learnings the whole team should reuse). Search for more with the memory_search tool.",
        );
    }
    if text.len() > MAX_CHARS {
        let mut cut = MAX_CHARS;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push('…');
    }
    Ok(Digest {
        text,
        source,
        shown,
    })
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
        vars.insert("PF_MEMORY_RECALL_BUDGET_MS".to_string(), "300".to_string());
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
    fn digests_drop_repeats_and_follow_ups_list_only_new_facts() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = HashMap::new();
        vars.insert(
            "GRAPHITI_MCP_URL".to_string(),
            "http://10.255.255.1:9/mcp".to_string(),
        );
        vars.insert("PF_MEMORY_RECALL_BUDGET_MS".to_string(), "200".to_string());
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
}
