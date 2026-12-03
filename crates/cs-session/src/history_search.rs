//! Deep search of past sessions: inside their conversations (Claude Code
//! transcripts, Kiro's saved chats), not only their titles.
//!
//! Transcripts are megabytes each and there can be hundreds, so nothing is
//! loaded whole: each file is streamed line by line, a line is only parsed
//! when its raw bytes contain the query (case-insensitive, ASCII), and a file
//! stops at its first real match. Files are scanned on a few threads, newest
//! first, and the search stops once `limit` sessions matched (or after
//! [`SEARCH_TIME`]).

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// A search gives up after this long (`truncated` says so).
const SEARCH_TIME: Duration = Duration::from_secs(4);
/// At most this many results, whatever is asked.
pub const MAX_LIMIT: usize = 100;
/// The snippet keeps about this many characters before and after the match.
const BEFORE: usize = 60;
const AFTER: usize = 140;
/// Lines longer than this (a pasted file, a huge tool result) are skipped.
const MAX_LINE: usize = 8 << 20;

/// How a conversation is stored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    /// Claude Code's `<config>/projects/<slug>/<id>.jsonl`.
    Claude,
    /// Kiro's `~/.kiro/sessions/<folder>/<id>/messages.jsonl`.
    Kiro,
    /// Antigravity's `~/.gemini/<app>/brain/<id>/.system_generated/logs/transcript.jsonl`.
    Antigravity,
}

/// A past session to search.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub engine: Option<String>,
    pub last_active: Option<u64>,
    /// Its conversation, if one is stored where it can be read.
    pub file: Option<(PathBuf, Format)>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub engine: Option<String>,
    /// Unix seconds.
    pub last_active: Option<u64>,
    /// Where it matched: `title`, `prompt` (the person) or `reply` (the agent).
    pub source: &'static str,
    /// The text around the match, on one line.
    pub snippet: String,
    /// The match in `snippet`, in UTF-16 units (as JavaScript counts).
    pub start: usize,
    pub len: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Sessions looked at.
    pub scanned: usize,
    /// Stopped before looking at every session (enough results, or out of time).
    pub truncated: bool,
    pub ms: u64,
}

/// Where `haystack` (already ASCII-lowercased) contains `needle` (lowercase).
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(haystack, needle)
}

/// One line around the match at byte `at` (length `n`) of `text`.
fn snippet(text: &str, at: usize, n: usize) -> (String, usize, usize) {
    let before = &text[..at];
    let from = before
        .char_indices()
        .rev()
        .nth(BEFORE.saturating_sub(1))
        .map_or(0, |(i, _)| i);
    let after = &text[at + n..];
    let to = after
        .char_indices()
        .nth(AFTER)
        .map_or(text.len(), |(i, _)| at + n + i);
    let one = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .collect()
    };
    let lead = if from > 0 { "…" } else { "" };
    let head = format!("{lead}{}", one(&text[from..at]).trim_start());
    let mid = one(&text[at..at + n]);
    let tail = format!("{}{}", one(&text[at + n..to]).trim_end(), if to < text.len() { "…" } else { "" });
    let utf16 = |s: &str| s.encode_utf16().count();
    let (start, len) = (utf16(&head), utf16(&mid));
    (format!("{head}{mid}{tail}"), start, len)
}

/// The first match of `needle` (lowercase) in `text`, as a snippet.
fn match_in(text: &str, needle: &str) -> Option<(String, usize, usize)> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find(needle)?;
    Some(snippet(text, at, needle.len()))
}

/// Text blocks of a message's `content` (a string, or parts with `text`).
fn blocks<'a>(content: &'a Value, source: &'static str, out: &mut Vec<(&'static str, &'a str)>) {
    match content {
        Value::String(s) => out.push((source, s.as_str())),
        Value::Array(parts) => {
            for p in parts {
                if (p["type"] == "text" || p["type"].is_null())
                    && let Some(t) = p["text"].as_str()
                {
                    out.push((source, t));
                }
            }
        }
        _ => {}
    }
}

/// What the person and the agent said on one transcript line.
fn texts(v: &Value, format: Format) -> Vec<(&'static str, &str)> {
    let mut out = Vec::new();
    match format {
        Format::Claude => {
            if v["isSidechain"] == true || v["isMeta"] == true {
                return out;
            }
            match v["type"].as_str() {
                Some("user") => blocks(&v["message"]["content"], "prompt", &mut out),
                Some("assistant") => blocks(&v["message"]["content"], "reply", &mut out),
                _ => {}
            }
            // What the CLI wraps around commands isn't something anyone said.
            out.retain(|(_, t)| {
                let t = t.trim_start();
                !(t.starts_with('<') || t.starts_with("Caveat:"))
            });
        }
        Format::Kiro => match v["payload"]["type"].as_str() {
            Some("user") => blocks(&v["payload"]["content"], "prompt", &mut out),
            Some("assistant") => blocks(&v["payload"]["content"], "reply", &mut out),
            _ => {}
        },
        Format::Antigravity => match v["type"].as_str() {
            Some("USER_INPUT") => {
                if let Some(t) = v["content"].as_str() {
                    out.push(("prompt", t));
                }
            }
            Some("PLANNER_RESPONSE") => {
                if let Some(t) = v["content"].as_str() {
                    out.push(("reply", t));
                }
            }
            _ => {}
        },
    }
    out
}

/// The first place `file` says `needle`: (source, snippet, start, len).
fn scan(
    path: &Path,
    format: Format,
    needle: &str,
    raw_needle: &[u8],
    stop: &AtomicBool,
) -> Option<(&'static str, String, usize, usize)> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line = Vec::with_capacity(64 * 1024);
    let mut lower = Vec::with_capacity(64 * 1024);
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        if line.len() > MAX_LINE {
            continue;
        }
        lower.clear();
        lower.extend_from_slice(&line);
        lower.make_ascii_lowercase();
        if find(&lower, raw_needle).is_none() {
            continue;
        }
        // Only a line with the words in it is parsed: matches are rare.
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        for (source, text) in texts(&v, format) {
            if let Some((s, start, len)) = match_in(text, needle) {
                return Some((source, s, start, len));
            }
        }
    }
}

/// Search `candidates` (newest first) for `query`; at most `limit` sessions,
/// each with its first match.
pub fn search(candidates: &[Candidate], query: &str, limit: usize) -> Found {
    let started = Instant::now();
    let limit = limit.clamp(1, MAX_LIMIT);
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Found {
            hits: Vec::new(),
            scanned: 0,
            truncated: false,
            ms: 0,
        };
    }
    // In the JSON on disk, quotes, backslashes and controls are escaped.
    let raw = serde_json::to_string(&needle).unwrap_or_default();
    let raw_needle = raw.as_bytes()[1..raw.len() - 1].to_vec();
    let deadline = started + SEARCH_TIME;

    let next = AtomicUsize::new(0);
    let matched = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let out_of_time = AtomicBool::new(false);
    let scanned = AtomicUsize::new(0);
    let hits: Mutex<Vec<(usize, Hit)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 8);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    // Files are taken in order: once enough matched, every
                    // file not yet taken is older than the matches.
                    if matched.load(Ordering::Relaxed) >= limit || stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if Instant::now() > deadline {
                        out_of_time.store(true, Ordering::Relaxed);
                        stop.store(true, Ordering::Relaxed);
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(c) = candidates.get(i) else { return };
                    scanned.fetch_add(1, Ordering::Relaxed);
                    let found = match_in(&c.title, &needle)
                        .map(|(s, start, len)| ("title", s, start, len))
                        .or_else(|| {
                            let (path, format) = c.file.as_ref()?;
                            scan(path, *format, &needle, &raw_needle, &stop)
                        });
                    if let Some((source, snippet, start, len)) = found {
                        matched.fetch_add(1, Ordering::Relaxed);
                        hits.lock().unwrap_or_else(|e| e.into_inner()).push((
                            i,
                            Hit {
                                id: c.id.clone(),
                                title: c.title.clone(),
                                cwd: c.cwd.clone(),
                                engine: c.engine.clone(),
                                last_active: c.last_active,
                                source,
                                snippet,
                                start,
                                len,
                            },
                        ));
                    }
                }
            });
        }
    });
    let mut hits = hits.into_inner().unwrap_or_else(|e| e.into_inner());
    hits.sort_by_key(|(i, _)| *i);
    let scanned = scanned.into_inner().min(candidates.len());
    let truncated = out_of_time.into_inner() || (hits.len() >= limit && scanned < candidates.len());
    Found {
        hits: hits.into_iter().take(limit).map(|(_, h)| h).collect(),
        scanned,
        truncated,
        ms: started.elapsed().as_millis() as u64,
    }
}

/// Every Claude Code transcript under `projects` by session id: one listing
/// for the whole search, not one per session.
pub fn claude_transcripts(projects: &Path) -> std::collections::HashMap<String, PathBuf> {
    let mut out = std::collections::HashMap::new();
    for dir in fs::read_dir(projects).into_iter().flatten().flatten() {
        for f in fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "jsonl")
                && let Some(stem) = p.file_stem()
            {
                out.entry(stem.to_string_lossy().into_owned()).or_insert(p);
            }
        }
    }
    out
}

/// Every Kiro conversation under `root` (`~/.kiro/sessions`) by its id.
pub fn kiro_conversations(root: &Path) -> std::collections::HashMap<String, PathBuf> {
    let mut out = std::collections::HashMap::new();
    for dir in fs::read_dir(root).into_iter().flatten().flatten() {
        for s in fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let p = s.path().join("messages.jsonl");
            if p.is_file() {
                out.insert(s.file_name().to_string_lossy().into_owned(), p);
            }
        }
    }
    out
}

/// Every Antigravity transcript under `gemini_dir` (`~/.gemini`) by conversation id.
pub fn antigravity_transcripts(gemini_dir: &Path) -> std::collections::HashMap<String, PathBuf> {
    let mut out = std::collections::HashMap::new();
    for sub in ["antigravity-cli", "antigravity", "antigravity-ide"] {
        let brain = gemini_dir.join(sub).join("brain");
        for s in fs::read_dir(brain).into_iter().flatten().flatten() {
            let p = s.path().join(".system_generated/logs/transcript.jsonl");
            if p.is_file() {
                out.entry(s.file_name().to_string_lossy().into_owned()).or_insert(p);
            }
        }
    }
    out
}

/// When a file last changed (Unix seconds).
pub fn modified(p: &Path) -> Option<u64> {
    fs::metadata(p)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn claude_line(kind: &str, text: &str) -> String {
        let content = if kind == "user" {
            json!(text)
        } else {
            json!([{"type": "text", "text": text}, {"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "needle-in-a-tool"}}])
        };
        json!({"type": kind, "sessionId": "x", "message": {"role": kind, "content": content}}).to_string()
    }

    fn candidate(id: &str, title: &str, file: Option<(PathBuf, Format)>) -> Candidate {
        Candidate {
            id: id.into(),
            title: title.into(),
            cwd: "/w".into(),
            engine: None,
            last_active: Some(1),
            file,
        }
    }

    #[test]
    fn finds_words_inside_conversations_with_a_snippet() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.jsonl");
        let lines = [
            claude_line("user", "<command-name>/clear</command-name> Flaky"),
            claude_line("user", "Why does the checkout test fail on CI?"),
            claude_line("assistant", "Because the \"Payment\" mock times out — the FLAKY one.\nI raised it."),
        ];
        fs::write(&a, lines.join("\n")).unwrap();
        let k = dir.path().join("messages.jsonl");
        fs::write(
            &k,
            concat!(
                r#"{"payload":{"type":"agent_note","content":"<session_context> payment"}}"#, "\n",
                r#"{"payload":{"type":"tool_result","content":"payment logs"}}"#, "\n",
                r#"{"payload":{"type":"assistant","content":"The payment page now uses Stripe élan"}}"#, "\n",
            ),
        )
        .unwrap();
        let cands = vec![
            candidate("new", "Payments refactor", None),
            candidate("a", "Checkout", Some((a.clone(), Format::Claude))),
            candidate("k", "Kiro chat", Some((k.clone(), Format::Kiro))),
            candidate("gone", "Nothing here", Some((dir.path().join("missing.jsonl"), Format::Claude))),
        ];
        // A title matches first; conversations by what was said, not JSON or tool calls.
        let found = search(&cands, "payment", 10);
        let ids: Vec<_> = found.hits.iter().map(|h| (h.id.as_str(), h.source)).collect();
        assert_eq!(ids, [("new", "title"), ("a", "reply"), ("k", "reply")]);
        let h = &found.hits[1];
        let marked: String = h.snippet.encode_utf16().skip(h.start).take(h.len).map(|u| char::from_u32(u as u32).unwrap()).collect();
        assert_eq!(marked, "Payment");
        assert!(!h.snippet.contains('\n'));
        assert_eq!(found.scanned, 4);
        assert!(!found.truncated);
        // Case-insensitive; the CLI's own wrappers and tool calls don't count.
        let found = search(&cands, "FLAKY", 10);
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].source, "reply");
        assert!(search(&cands, "needle-in-a-tool", 10).hits.is_empty());
        assert_eq!(search(&cands, "checkout", 10).hits[0].source, "title");
        assert_eq!(search(&cands, "why does the checkout", 10).hits[0].source, "prompt");
        // Quotes are escaped on disk; non-ASCII is found as typed.
        assert_eq!(search(&cands, "\"payment\" mock", 10).hits.len(), 1);
        assert_eq!(search(&cands, "stripe élan", 10).hits[0].id, "k");
        assert!(search(&cands, "  ", 10).hits.is_empty());
    }

    #[test]
    fn stops_at_the_limit_keeping_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let cands: Vec<Candidate> = (0..40)
            .map(|i| {
                let p = dir.path().join(format!("{i}.jsonl"));
                fs::write(&p, claude_line("user", &format!("session {i} mentions the gizmo"))).unwrap();
                candidate(&format!("s{i}"), &format!("S{i}"), Some((p, Format::Claude)))
            })
            .collect();
        let found = search(&cands, "gizmo", 5);
        assert_eq!(
            found.hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            ["s0", "s1", "s2", "s3", "s4"]
        );
        assert!(found.truncated);
        assert!(found.scanned < 40, "scanned {}", found.scanned);
    }

    /// A synthetic history: `cargo test -p cs-session --release history_search_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn history_search_timing() {
        let dir = tempfile::tempdir().unwrap();
        let filler = "lorem ipsum dolor sit amet, consectetur adipiscing elit ".repeat(30);
        let (sessions, lines) = (300, 600); // ~1 MB each
        let mut cands = Vec::new();
        for i in 0..sessions {
            let p = dir.path().join(format!("{i}.jsonl"));
            let mut f = std::io::BufWriter::new(fs::File::create(&p).unwrap());
            for n in 0..lines {
                let kind = if n % 2 == 0 { "user" } else { "assistant" };
                let extra = if i == 250 && n == lines - 3 { " the zebra-crossing bug" } else { "" };
                writeln!(f, "{}", claude_line(kind, &format!("{filler}{n}{extra}"))).unwrap();
            }
            drop(f);
            cands.push(candidate(&format!("s{i}"), &format!("Session {i}"), Some((p, Format::Claude))));
        }
        let mb: u64 = cands.iter().map(|c| fs::metadata(&c.file.as_ref().unwrap().0).unwrap().len()).sum::<u64>() >> 20;
        for (q, limit) in [("zebra-crossing", 20), ("nothing-matches-this", 20), ("lorem", 20), ("Session 1", 20)] {
            let t = Instant::now();
            let found = search(&cands, q, limit);
            eprintln!(
                "history_search {q:?}: {} hits, scanned {} of {sessions} sessions ({mb} MB), {} ms (wall {} ms), truncated {}",
                found.hits.len(),
                found.scanned,
                found.ms,
                t.elapsed().as_millis(),
                found.truncated
            );
        }
        assert_eq!(search(&cands, "zebra-crossing", 20).hits[0].id, "s250");
    }
}
