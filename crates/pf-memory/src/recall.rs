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
}

const MAX_FACTS: usize = 8;
const MAX_LOCAL: usize = 6;
const MAX_CHARS: usize = 2200;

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

/// Build the digest. `scope` names the cache slot (`session` or `task`).
pub fn digest(
    cfg: &Config,
    ledger: &Ledger,
    project: &str,
    query: &str,
    scope: &str,
) -> Result<Digest> {
    let facts = graph_facts(cfg, query);
    let cache = cache_path(cfg, project, scope);
    let (graph_part, source) = match facts {
        Some(facts) => {
            let part = if facts.is_empty() {
                String::new()
            } else {
                format!(
                    "Facts from the memory graph:\n{}\n",
                    facts
                        .iter()
                        .map(|f| format!("- {f}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            };
            let _ = std::fs::create_dir_all(cfg.cache_dir())
                .and_then(|_| std::fs::write(&cache, &part));
            (part, Source::Live)
        }
        None => match std::fs::read_to_string(&cache) {
            Ok(part) => (part, Source::Cached),
            Err(_) => (String::new(), Source::LedgerOnly),
        },
    };

    let local = ledger.recent_for_project(project, MAX_LOCAL)?;
    let local_part = if local.is_empty() {
        String::new()
    } else {
        let rows: Vec<String> = local
            .iter()
            .map(|e| {
                let who = if e.space == Space::Team {
                    format!("team, {}", e.author)
                } else {
                    "private".into()
                };
                format!("- [{}; {who}] {}", e.kind.as_str(), e.text)
            })
            .collect();
        format!("Recent learnings for this project:\n{}\n", rows.join("\n"))
    };

    let note = match source {
        Source::Live => "",
        Source::Cached => " (graph slow or offline: showing cached digest)",
        Source::LedgerOnly => " (graph offline: local ledger only)",
    };
    let mut text = format!("Learning memory for project `{project}`{note}.\n");
    if graph_part.is_empty() && local_part.is_empty() {
        text.push_str("No learnings recorded yet for this project.\n");
    } else {
        text.push_str(&graph_part);
        text.push_str(&local_part);
    }
    text.push_str(
        "Record what worked and what didn't with the memory_record tool (space: private by default, team only for \
learnings the whole team should reuse). Search more with the graphiti search_memory_facts / search_nodes tools.",
    );
    if text.len() > MAX_CHARS {
        let mut cut = MAX_CHARS;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push('…');
    }
    Ok(Digest { text, source })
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
        let d = digest(&cfg, &ledger, "app", "app", "session").unwrap();
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(d.source, Source::LedgerOnly);
        assert!(d.text.contains("npm ci fails on node 26"));

        std::fs::create_dir_all(cfg.cache_dir()).unwrap();
        std::fs::write(
            cache_path(&cfg, "app", "session"),
            "Facts from the memory graph:\n- cached fact\n",
        )
        .unwrap();
        let d = digest(&cfg, &ledger, "app", "app", "session").unwrap();
        assert_eq!(d.source, Source::Cached);
        assert!(d.text.contains("cached fact") && d.text.contains("cached digest"));
    }
}
