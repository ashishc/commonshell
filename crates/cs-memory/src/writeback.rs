//! Write-back: record learnings as episodes, and at session end summarise the
//! transcript into the ones Claude did not record itself — approaches that
//! worked, approaches that failed and why, decisions, environment facts.
//!
//! Summaries go to the private space. Team episodes are recorded
//! deliberately (by Claude via `memory_record`, or `cs memory record --space team`), or by team
//! sync, from private ones that aren't from personal tasks (`share`).

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::ledger::Origin;
use crate::{Config, Episode, Kind, Ledger, Reason, Space, llm};

/// Store one learning. A failed one must carry its reason. Returns the episode
/// (graph ingestion and sync happen later).
#[allow(clippy::too_many_arguments)]
pub fn record(
    cfg: &Config,
    ledger: &Ledger,
    space: Space,
    kind: Kind,
    project: Option<String>,
    text: &str,
    reason: Reason,
    session_id: Option<&str>,
) -> Result<Episode> {
    // Guidance already kept (the prompt hook keeps it as the user says it):
    // the same rule recorded again is the one kept, not a second copy.
    if space == Space::Private
        && let Some(kept) = crate::guidance::already_kept(ledger, project.as_deref(), text.trim())?
    {
        return Ok(kept);
    }
    let e = Episode::new(&cfg.user_id, space, kind, project, text).with_reason(reason);
    e.check_new()?;
    // The same learning recorded again (to supersede one, say) is the one kept.
    if let Some(kept) = same_recorded(ledger, &e)? {
        return Ok(kept);
    }
    // Shared learnings leave this machine: never one with a secret in it.
    if space == Space::Team
        && let Some(kind) = crate::secrets::find(&e.full_text())
    {
        crate::hooks::log(cfg, &format!("refused to share a learning: it looks like it holds a {kind}"));
        ledger.bump_meta("shares_refused")?;
        bail!(
            "not shared: this learning looks like it holds a {kind}. Remove the secret (or record it as private) and try again"
        );
    }
    ledger.insert(&e, Origin::Local, session_id)?;
    cs_core::telemetry::record(cs_core::telemetry::Event::LearningRecorded { kind: kind.as_str() });
    Ok(e)
}

/// An episode already kept with exactly the same kind, space, project and text.
fn same_recorded(ledger: &Ledger, e: &Episode) -> Result<Option<Episode>> {
    let kept = match &e.project {
        Some(p) => ledger.recent_for_project(p, 500)?,
        None => ledger.all(Some(e.space))?,
    };
    Ok(kept.into_iter().find(|k| {
        k.kind == e.kind && k.space == e.space && k.project == e.project && k.full_text() == e.full_text()
    }))
}

/// Learnings shown alongside a newly recorded one.
pub const SIMILAR: usize = 3;

/// Learnings already kept that are about the same thing as `e`, closest
/// first, so the agent recording it can tell whether it replaces one.
pub fn similar(ledger: &Ledger, e: &Episode, limit: usize) -> Result<Vec<crate::search::Hit>> {
    let hits = crate::search::search(ledger, &e.full_text(), None, e.project.as_deref(), 10)?;
    Ok(hits
        .into_iter()
        .filter(|h| h.episode.uuid != e.uuid && !h.older)
        .filter(|h| h.relevance.is_some_and(|r| r >= cs_core::rerank::RELEVANT))
        .take(limit)
        .collect())
}

/// Mark the learning `old` (an episode ID) as replaced by `new`: search ranks it
/// after `new`, and recall stops offering it.
pub fn supersede(ledger: &Ledger, old: &str, new: &Episode, why: &str) -> Result<()> {
    let Some(prev) = ledger.get(old)? else { bail!("no learning with id {old}") };
    if prev.uuid == new.uuid {
        return Ok(());
    }
    let from = crate::learnlog::learned_episode(ledger, &prev)?;
    let to = crate::learnlog::learned_episode(ledger, new)?;
    // Shared only when both are: a private learning stays this machine's business.
    let scope = if prev.space == Space::Team && new.space == Space::Team {
        crate::learnlog::Scope::Shared
    } else {
        crate::learnlog::Scope::Project
    };
    crate::learnlog::append(
        ledger,
        scope,
        crate::learnlog::Body::SupersededBy { learning: from, by: to, why: why.to_string() },
    )?;
    Ok(())
}

const MAX_TRANSCRIPT: usize = 40_000;

const SYSTEM: &str = "You turn part of a coding-agent session transcript into durable learnings, so that future \
sessions on this project get the work right the first time, without the user having to repeat themselves. \
Return only JSON: {\"episodes\": [{\"kind\": \"worked|failed|decision|environment\", \"text\": \"...\", \
\"why\": \"...\", \"instead\": \"...\"}]}. \
Keep what a future agent would otherwise get wrong or have to ask about: how the user wants things done in general \
(standing preferences, corrections they made, conventions they enforced: kind decision, text starting \
\"User guidance: \"; never an instruction that only applied to this one task, such as \"don't change any files\" or \
\"answer briefly\"); commands and \
workflows that worked here (build, test, run, deploy); environment facts (tools, versions, paths, quirks); and \
approaches that failed. Each text is one self-contained sentence or two, specific enough to reuse without the \
transcript (name commands, files, tools, versions). For a failed approach, text is what was tried, why is what made it \
fail (required), and instead is what worked or should be done instead (omit when unknown). Leave out why and instead \
for other kinds. Skip one-off details of this task that won't come up again, anything already known (listed), \
chit-chat, secrets, tokens and personal data. At most 6 episodes; return {\"episodes\": []} when nothing is worth \
keeping.";

/// Tool calls a stretch of work needs before a turn's end summarises it (smaller
/// stretches wait and are summarised with the work that follows).
pub const MIN_TURN_WORK: usize = 4;
/// Known learnings given to the summariser (the closest to the new work).
const KNOWN_FOR_SUMMARY: usize = 10;

/// What in a stretch of transcript only an LLM can turn into learnings:
/// research (web lookups), or the user correcting or guiding the agent.
/// Procedures (a command that failed, then worked changed) need no LLM.
pub fn has_candidates(part: &str) -> bool {
    for raw in part.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { continue };
        if crate::procedure::is_typed_prompt(&v) {
            let t = match &v["message"]["content"] {
                Value::String(s) => s.clone(),
                c => c.as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
            };
            if crate::grading::redirect(&t).is_some() || !crate::guidance::extract(&t).is_empty() {
                return true;
            }
        }
        for b in v["message"]["content"].as_array().into_iter().flatten() {
            if b["type"] == "tool_use" {
                let probe = serde_json::json!({"tool_name": b["name"], "tool_input": b["input"]});
                if crate::research::lookup_of(&probe).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

/// The part of a session's transcript not summarised yet, and where it ends.
fn unsummarised<'a>(ledger: &Ledger, session_id: &str, text: &'a str) -> Result<(Vec<&'a str>, usize)> {
    let done: usize = ledger
        .get_meta(&format!("summarised:{session_id}"))?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let lines: Vec<&str> = text.lines().collect();
    let n = lines.len();
    Ok((lines.into_iter().skip(done).collect(), n))
}

/// Whether the work since the last summary is worth an LLM call: enough of it,
/// and something only an LLM can learn from (see [`has_candidates`]).
pub fn needs_summary(ledger: &Ledger, session_id: &str, text: &str, min_work: usize) -> Result<bool> {
    let (part, _) = unsummarised(ledger, session_id, text)?;
    let part = part.join("\n");
    Ok(part.matches("\"type\":\"tool_use\"").count() >= min_work && has_candidates(&part))
}

/// Keep the procedures found in a session since it was last checked, as
/// private learnings (no LLM). Returns the new ones.
pub fn keep_procedures(cfg: &Config, ledger: &Ledger, session_id: &str, text: &str, project: &str) -> Result<Vec<Episode>> {
    let mark = format!("procedures:{session_id}");
    let done: usize = ledger.get_meta(&mark)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    let lines: Vec<&str> = text.lines().collect();
    if done >= lines.len() {
        return Ok(Vec::new());
    }
    // From the start of the turn the checkpoint fell in, so a turn is seen whole.
    let start = lines[..done]
        .iter()
        .rposition(|l| serde_json::from_str::<Value>(l).ok().is_some_and(|v| crate::procedure::is_typed_prompt(&v)))
        .unwrap_or(0);
    let known: Vec<Episode> = ledger
        .recent_for_project(project, 500)?
        .into_iter()
        .filter(|e| e.kind == Kind::Procedure)
        .collect();
    let mut out: Vec<Episode> = Vec::new();
    for p in crate::procedure::extract(&lines[start..].join("\n")) {
        let text = p.text();
        let dup = known.iter().chain(&out).any(|e| {
            e.procedure.as_ref().is_some_and(|q| q.failed == p.failed && q.steps == p.steps) || same_text(&e.text, &text)
        });
        if dup {
            continue;
        }
        let mut e = Episode::new(&cfg.user_id, Space::Private, Kind::Procedure, Some(project.to_string()), &text);
        e.procedure = Some(p);
        e.check_new()?;
        ledger.insert(&e, Origin::Local, Some(session_id))?;
        out.push(e);
    }
    ledger.set_meta(&mark, &lines.len().to_string())?;
    Ok(out)
}

/// Summarise what is left of a finished session (once). Returns the new episodes.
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
    let out = summarise_new(cfg, ledger, session_id, transcript, cwd, 1)?;
    ledger.finish_writeback(session_id)?;
    Ok(out)
}

/// Summarise the part of a session not summarised yet, once it holds at least
/// `min_work` tool calls (a turn's end passes [`MIN_TURN_WORK`]; a session's end, 1).
/// Uses the configured LLM, else the person's own Claude Code login; with
/// neither, Claude records learnings itself during the session (memory_record).
pub fn summarise_new(
    cfg: &Config,
    ledger: &Ledger,
    session_id: &str,
    transcript: &Path,
    cwd: &Path,
    min_work: usize,
) -> Result<Vec<Episode>> {
    if !llm::available(cfg) {
        return Ok(Vec::new());
    }
    let Some(login) = llm::login_for(cwd) else {
        return Ok(Vec::new());
    };
    // One summary at a time (a turn's end and the session's end can overlap),
    // so the same work is never summarised twice.
    std::fs::create_dir_all(&cfg.home)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cfg.home.join("summary.lock"))?;
    lock.lock()?;
    let raw = std::fs::read_to_string(transcript)
        .with_context(|| format!("read transcript {}", transcript.display()))?;
    let text = crate::antigravity::normalize_transcript(&raw);
    let mark = format!("summarised:{session_id}");
    let (part, total) = unsummarised(ledger, session_id, &text)?;
    if part.is_empty() {
        return Ok(Vec::new());
    }
    let part = part.join("\n");
    let work = part.matches("\"type\":\"tool_use\"").count();
    if work < min_work {
        return Ok(Vec::new());
    }
    let project = crate::project_name(cwd);
    // Procedures are kept without an LLM; the call is only for what needs one.
    keep_procedures(cfg, ledger, session_id, &text, &project)?;
    let condensed = condense(&part);
    if condensed.trim().is_empty() || !has_candidates(&part) {
        ledger.set_meta(&mark, &total.to_string())?;
        return Ok(Vec::new());
    }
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
    // What the project already knows, so it isn't learned twice: the learnings
    // closest to this work (all of them are still checked against the reply).
    let mut known = recorded.clone();
    for e in ledger.recent_for_project(&project, 500)? {
        if !known.iter().any(|r| r.uuid == e.uuid) {
            known.push(e);
        }
    }
    crate::search::index_pending(ledger)?;
    let vectors: std::collections::HashMap<String, Vec<f32>> = ledger.vectors()?.into_iter().collect();
    let here = cs_core::embed::embed(&condensed.chars().take(2000).collect::<String>())?;
    let mut closest: Vec<(f32, &Episode)> = known
        .iter()
        .map(|e| (vectors.get(&e.uuid).map(|v| cs_core::embed::cosine(v, &here)).unwrap_or(0.0), e))
        .collect();
    closest.sort_by(|a, b| b.0.total_cmp(&a.0));
    let already: Vec<String> = closest
        .iter()
        .take(KNOWN_FOR_SUMMARY)
        .map(|(_, e)| format!("- {}", e.full_text()))
        .collect();
    recorded = known;
    let prompt = format!(
        "Project: {project}\nAlready known:\n{}\n\nTranscript (the part not summarised yet):\n{condensed}",
        if already.is_empty() {
            "(none)".to_string()
        } else {
            already.join("\n")
        }
    );
    let reply = llm::summarise(cfg, &login, SYSTEM, &prompt)?;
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
        let mut kind = Kind::parse(item["kind"].as_str().unwrap_or("note"));
        let reason = Reason::new(item["why"].as_str(), item["instead"].as_str());
        // A failure the model gave no reason for is kept as a plain note.
        if kind == Kind::Failed && reason.why.is_none() {
            kind = Kind::Note;
        }
        out.push(record(
            cfg,
            ledger,
            Space::Private,
            kind,
            Some(project.clone()),
            text,
            reason,
            Some(session_id),
        )?);
    }
    ledger.set_meta(&mark, &total.to_string())?;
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
    fn a_new_learning_shows_the_close_ones_and_can_replace_one() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let l = Ledger::open(&cfg.ledger_path()).unwrap();
        let rec = |kind, text: &str| {
            record(&cfg, &l, Space::Private, kind, Some("app".into()), text, Reason::new(None, None), None).unwrap()
        };
        let old = rec(Kind::Environment, "The phone web app is deployed with `wrangler pages deploy dist-pwa --project-name app`.");
        rec(Kind::Worked, "Kiro tabs keep their conversation across restarts with --resume-id.");
        let text = "The phone web app now deploys with `npm run deploy:pwa`; the old wrangler pages deploy command is gone.";
        let new = rec(Kind::Environment, text);
        let close: Vec<String> = similar(&l, &new, SIMILAR).unwrap().into_iter().map(|h| h.episode.uuid).collect();
        assert_eq!(close, [old.uuid.clone()]);

        // Recorded again to replace the old one: the same episode, not a copy.
        let again = rec(Kind::Environment, text);
        assert_eq!(again.uuid, new.uuid);
        supersede(&l, &old.uuid, &again, "newer").unwrap();
        let hits = crate::search::search(&l, "how do I deploy the phone web app", None, Some("app"), 5).unwrap();
        assert_eq!(hits[0].episode.uuid, new.uuid);
        assert!(hits.iter().find(|h| h.episode.uuid == old.uuid).is_none_or(|h| h.older));
        assert!(similar(&l, &new, SIMILAR).unwrap().is_empty());
    }

    #[cfg(unix)] // a shell-script stand-in for `claude`
    #[test]
    fn work_is_summarised_once_it_adds_up_with_the_claude_login() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // A stand-in `claude`: reads the prompt, answers with one learning.
        let fake = dir.path().join("claude");
        std::fs::write(
            &fake,
            "#!/bin/sh\ncat > /dev/null\necho '{\"episodes\": [{\"kind\": \"worked\", \"text\": \"Run make ship to deploy.\"}]}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: only this test reads CS_CLAUDE_BIN.
        unsafe { std::env::set_var("CS_CLAUDE_BIN", &fake) };
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"make ship"}}]}}"#;
        let t = dir.path().join("t.jsonl");
        let mut lines = vec![r#"{"type":"user","message":{"content":"deploy it. Always deploy with make ship instead of the old script."}}"#.to_string(), tool.into(), tool.into()];
        std::fs::write(&t, lines.join("\n")).unwrap();

        // Two tool calls: not enough work yet at a turn's end.
        let run = || summarise_new(&cfg, &ledger, "s1", &t, Path::new("/x/app"), MIN_TURN_WORK).unwrap();
        assert!(run().is_empty());
        lines.extend([tool.to_string(), tool.into()]);
        std::fs::write(&t, lines.join("\n")).unwrap();
        let eps = run();
        assert_eq!(eps.len(), 1);
        assert_eq!(eps[0].text, "Run make ship to deploy.");
        // Already summarised: nothing new, and the same learning isn't kept twice.
        assert!(run().is_empty());
        lines.extend([tool.to_string(), tool.into(), tool.into(), tool.into()]);
        std::fs::write(&t, lines.join("\n")).unwrap();
        assert!(run().is_empty(), "known learning repeated");
        // The session's end summarises the rest once.
        assert!(summarise_session(&cfg, &ledger, "s1", &t, Path::new("/x/app")).unwrap().is_empty());
        assert!(ledger.writeback_done("s1").unwrap());
        unsafe { std::env::remove_var("CS_CLAUDE_BIN") };
    }

    #[test]
    fn plain_work_needs_no_llm_and_procedures_are_kept_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let ledger = Ledger::open(&cfg.ledger_path()).unwrap();
        let call = |id: &str, cmd: &str| format!(r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"{cmd}"}}}}]}}}}"#);
        let res = |id: &str, err: bool| format!(r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","is_error":{err},"content":"x refused"}}]}}}}"#);
        let t = [
            r#"{"type":"user","message":{"content":"Run the tests."}}"#.to_string(),
            call("1", "make test"),
            res("1", true),
            call("2", "cat Makefile"),
            res("2", false),
            call("3", "APP_ENV=test make test"),
            res("3", false),
            call("4", "git status"),
            res("4", false),
        ]
        .join("\n");
        assert!(!has_candidates(&t), "no research, no correction");
        assert!(!needs_summary(&ledger, "s", &t, MIN_TURN_WORK).unwrap());
        let kept = keep_procedures(&cfg, &ledger, "s", &t, "app").unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].kind, Kind::Procedure);
        assert_eq!(kept[0].procedure.as_ref().unwrap().verify.as_deref(), Some("APP_ENV=test make test"));
        // Seen once: the same transcript again keeps nothing new.
        assert!(keep_procedures(&cfg, &ledger, "s", &t, "app").unwrap().is_empty());
        // A correction, or a web lookup, is something for the LLM.
        assert!(has_candidates(r#"{"type":"user","message":{"content":"No, that's wrong: use the staging database."}}"#));
        assert!(has_candidates(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"WebSearch","input":{"query":"x"}}]}}"#));
    }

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
