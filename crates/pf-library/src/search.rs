//! Search over everything in the library that has been synced, without
//! downloading any file: semantic (local embeddings) and full-text results
//! merged by reciprocal rank, plus matches on file paths.

use std::collections::HashMap;

use anyhow::Result;
use serde::Serialize;

use crate::Library;

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub collection: String,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub snippet: String,
    pub score: f32,
}

/// Rank constant for reciprocal-rank fusion.
const K: f32 = 60.0;
const CANDIDATES: usize = 60;
const SNIPPET_CHARS: usize = 600;

pub fn search(
    lib: &Library,
    query: &str,
    limit: usize,
    collection: Option<&str>,
) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let mut score: HashMap<i64, f32> = HashMap::new();

    // Semantic: cosine over every chunk embedding (unit vectors).
    let q = pf_core::embed::embed(query)?;
    let mut sem: Vec<(i64, f32)> = lib
        .store
        .all_embeddings(collection)?
        .into_iter()
        .map(|(id, _, e)| (id, pf_core::embed::cosine(&q, &e)))
        .collect();
    sem.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (rank, (id, _)) in sem.iter().take(CANDIDATES).enumerate() {
        *score.entry(*id).or_default() += 1.0 / (K + rank as f32 + 1.0);
    }
    // Full text (BM25).
    for (rank, (id, _)) in lib.store.fts(query, CANDIDATES)?.iter().enumerate() {
        *score.entry(*id).or_default() += 1.0 / (K + rank as f32 + 1.0);
    }

    let mut ranked: Vec<(i64, f32)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut hits: Vec<Hit> = Vec::new();
    for (id, s) in ranked {
        let (sha, c) = lib.store.chunk(id)?;
        for (col, path) in lib.store.locations(&sha, collection)? {
            if hits
                .iter()
                .any(|h| h.collection == col && h.path == path && h.start_line == c.start)
            {
                continue;
            }
            hits.push(Hit {
                collection: col,
                path,
                start_line: c.start,
                end_line: c.end,
                snippet: snippet(&c.text),
                score: s,
            });
        }
        if hits.len() >= limit {
            break;
        }
    }

    // Files named like the query (a word of 3+ characters in the path).
    for word in query
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| w.len() >= 3)
    {
        for (col, path, _) in lib.store.files_matching(word, collection, 5)? {
            if hits.iter().any(|h| h.collection == col && h.path == path) {
                continue;
            }
            hits.push(Hit {
                collection: col,
                path,
                start_line: 0,
                end_line: 0,
                snippet: String::new(),
                score: 1.0 / (K + 1.0),
            });
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(limit);
    Ok(hits)
}

fn snippet(text: &str) -> String {
    if text.chars().count() <= SNIPPET_CHARS {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(SNIPPET_CHARS).collect::<String>())
    }
}
