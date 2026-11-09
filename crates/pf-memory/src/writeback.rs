//! Write-back: record learnings as episodes, and at session end summarise the
//! transcript into the ones Claude did not record itself — approaches that
//! worked, approaches that failed and why, decisions, environment facts.
//!
//! Summaries go to the private space. Team episodes are only ever recorded
//! deliberately (by Claude via `memory_record`, or `pf memory record --space team`).

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::ledger::Origin;
use crate::{Config, Episode, Kind, Ledger, Space, llm};

/// Store one learning. Returns the episode (graph ingestion and sync happen later).
pub fn record(
    cfg: &Config,
    ledger: &Ledger,
    space: Space,
    kind: Kind,
    project: Option<String>,
    text: &str,
    session_id: Option<&str>,
) -> Result<Episode> {
    let e = Episode::new(&cfg.user_id, space, kind, project, text);
    e.validate()?;
    ledger.insert(&e, Origin::Local, session_id)?;
    Ok(e)
}

const MAX_TRANSCRIPT: usize = 40_000;

const SYSTEM: &str = "You turn a coding-agent session transcript into durable learnings for future sessions. \
Return only JSON: {\"episodes\": [{\"kind\": \"worked|failed|decision|environment\", \"text\": \"...\"}]}. \
Each text is one self-contained sentence or two: the approach taken, the outcome, and why — specific enough to \
reuse without the transcript (name commands, files, tools, versions). Include approaches that failed and why. \
Skip chit-chat, anything already listed as recorded, secrets, tokens and personal data. At most 6 episodes; \
return {\"episodes\": []} when nothing is worth keeping.";

/// Summarise a finished session (once). Returns the new episodes.
pub fn summarise_session(
    cfg: &Config,
    ledger: &Ledger,
    session_id: &str,
    transcript: &Path,
    cwd: &Path,
) -> Result<Vec<Episode>> {
    if ledger.writeback_done(session_id)? {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(transcript)
        .with_context(|| format!("read transcript {}", transcript.display()))?;
    let condensed = condense(&text);
    if condensed.trim().is_empty() {
        ledger.finish_writeback(session_id)?;
        return Ok(Vec::new());
    }
    let project = crate::project_name(cwd);
    // What was recorded during the session. MCP servers are not told the
    // session id, so also count everything recorded here for this project
    // since the transcript began.
    let mut recorded = ledger.session_episodes(session_id)?;
    if let Some(since) = transcript_start(&text) {
        for e in ledger.recorded_since(&project, &since)? {
            if !recorded.iter().any(|r| r.uuid == e.uuid) {
                recorded.push(e);
            }
        }
    }
    let already: Vec<String> = recorded.iter().map(|e| format!("- {}", e.text)).collect();
    let prompt = format!(
        "Project: {project}\nAlready recorded this session:\n{}\n\nTranscript:\n{condensed}",
        if already.is_empty() {
            "(none)".to_string()
        } else {
            already.join("\n")
        }
    );
    let reply = llm::complete(cfg, SYSTEM, &prompt)?;
    let parsed = llm::extract_json(&reply)?;
    let mut out = Vec::new();
    for item in parsed["episodes"].as_array().into_iter().flatten().take(6) {
        let Some(text) = item["text"].as_str().filter(|t| !t.trim().is_empty()) else {
            continue;
        };
        // Models sometimes repeat what is already recorded.
        if recorded
            .iter()
            .chain(&out)
            .any(|e| same_text(&e.text, text))
        {
            continue;
        }
        let kind = Kind::parse(item["kind"].as_str().unwrap_or("note"));
        out.push(record(
            cfg,
            ledger,
            Space::Private,
            kind,
            Some(project.clone()),
            text,
            Some(session_id),
        )?);
    }
    ledger.finish_writeback(session_id)?;
    Ok(out)
}

/// When the transcript's first entry was written (RFC 3339).
fn transcript_start(jsonl: &str) -> Option<String> {
    jsonl.lines().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        let t = v["timestamp"].as_str()?;
        // Second precision, like episode timestamps, so string order works.
        let t = chrono::DateTime::parse_from_rfc3339(t).ok()?;
        Some(
            t.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        )
    })
}

/// Same learning, give or take a few words: at least 80% of the words in
/// common (Jaccard over lowercase words).
pub(crate) fn same_text(a: &str, b: &str) -> bool {
    let words = |s: &str| -> std::collections::HashSet<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return a == b;
    }
    let common = a.intersection(&b).count() as f64;
    common / (a.len() + b.len()) as f64 * 2.0 >= 0.8 && common / a.union(&b).count() as f64 >= 0.8
}

/// The parts of a Claude Code transcript (JSONL) worth summarising: what the
/// user asked, what the agent said, which tools it ran and which failed.
/// Keeps the end when it is too long.
pub fn condense(jsonl: &str) -> String {
    let mut lines = Vec::new();
    for raw in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let role = v["type"].as_str().unwrap_or_default();
        let content = &v["message"]["content"];
        match (role, content) {
            ("user", Value::String(s)) if !s.starts_with('<') => {
                lines.push(format!("USER: {}", clip(s, 1500)))
            }
            ("user" | "assistant", Value::Array(blocks)) => {
                for b in blocks {
                    match b["type"].as_str() {
                        Some("text") if role == "assistant" => lines.push(format!(
                            "AGENT: {}",
                            clip(b["text"].as_str().unwrap_or_default(), 1500)
                        )),
                        Some("text") => {
                            let t = b["text"].as_str().unwrap_or_default();
                            if !t.starts_with('<') {
                                lines.push(format!("USER: {}", clip(t, 1500)));
                            }
                        }
                        Some("tool_use") => lines.push(format!(
                            "TOOL {}: {}",
                            b["name"].as_str().unwrap_or("?"),
                            clip(&b["input"].to_string(), 300)
                        )),
                        Some("tool_result") if b["is_error"].as_bool() == Some(true) => {
                            let c = match &b["content"] {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            };
                            lines.push(format!("TOOL ERROR: {}", clip(&c, 400)));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = lines.join("\n");
    if out.len() > MAX_TRANSCRIPT {
        let mut cut = out.len() - MAX_TRANSCRIPT;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out = format!("[earlier part omitted]\n{}", &out[cut..]);
    }
    out
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcripts_condense_to_the_useful_parts() {
        let t = [
            r#"{"type":"user","message":{"role":"user","content":"fix the build"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"Running cargo"},{"type":"tool_use","name":"Bash","input":{"command":"cargo build"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"error[E0425]"}]}}"#,
            "garbage",
        ]
        .join("\n");
        let c = condense(&t);
        assert_eq!(
            c,
            "USER: fix the build\nAGENT: Running cargo\nTOOL Bash: {\"command\":\"cargo build\"}\nTOOL ERROR: error[E0425]"
        );
    }

    #[test]
    fn transcript_start_and_text_matching() {
        let t = "garbage\n{\"type\":\"user\",\"timestamp\":\"2026-11-09T12:07:34.512Z\"}\n";
        assert_eq!(transcript_start(t).as_deref(), Some("2026-11-09T12:07:34Z"));
        assert!(same_text("Use  make deps\n first", "use make deps first"));
        assert!(!same_text("a", "b"));
        assert!(same_text(
            "demo-app generates gen/version.h from the deps target; gen/ is a build artifact and should not be committed.",
            "demo-app generates gen/version.h from the deps target; gen/ is a build of build artifacts and should not be committed."
        ));
        assert!(!same_text(
            "make app needs make deps first",
            "port 5432 is taken by postgres"
        ));
    }

    #[test]
    fn long_transcripts_keep_the_end() {
        let line = r#"{"type":"user","message":{"content":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}}"#;
        let t = vec![line; 2000].join("\n")
            + "\n"
            + r#"{"type":"user","message":{"content":"the end"}}"#;
        let c = condense(&t);
        assert!(c.len() <= MAX_TRANSCRIPT + 40);
        assert!(c.ends_with("USER: the end"));
    }
}
