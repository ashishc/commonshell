//! Claude Code hooks, and the background job they start.
//!
//! - `SessionStart`: start the background job (pull, push leftovers, write
//!   back earlier sessions), then print the recall digest. Never waits on the network:
//!   the digest has its own time budget and falls back to the cache.
//! - `UserPromptSubmit`: grade what the last turn served (see [`crate::grading`]),
//!   a digest for the task (later prompts only add what is new), the user's
//!   guidance in the prompt kept for later tasks, and a hint to start fresh
//!   when the prompt changes topic in a long session.
//! - `Stop`: keep the research and procedures the turn found, grade what it
//!   served, and summarise the work when there is something an LLM is needed for.
//! - `SessionEnd`: queue the session for write-back and start the background
//!   job (summarise, ingest, push). Returns at once.
//!
//! The background job holds a lock file, so two never run at once; whatever
//! it cannot finish stays queued in the ledger for the next one.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

use crate::sync::{self, Phase};
use crate::{Config, Feature, Ledger, graphiti, recall, writeback};

/// What Claude Code sends a hook on stdin (fields we use).
#[derive(Debug, Default, Deserialize)]
pub struct HookInput {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    /// SessionStart: `startup`, `resume`, `clear` or `compact`.
    #[serde(default)]
    pub source: Option<String>,
}

impl HookInput {
    fn cwd(&self) -> PathBuf {
        self.cwd
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| "/".into())
    }

    /// The project the hook works for. An agent that `cd`s into a folder
    /// outside any repository (`~/.commonshell/memory`, say) is still on the
    /// session's project, not on a project named after that folder.
    pub(crate) fn project(&self) -> String {
        project_for(&self.cwd(), std::env::var_os("CLAUDE_PROJECT_DIR").as_deref().map(Path::new))
    }
}

fn project_for(cwd: &Path, session_dir: Option<&Path>) -> String {
    let in_repo = cwd.ancestors().any(|d| d.join(".git").exists());
    match session_dir.filter(|_| !in_repo) {
        Some(dir) => crate::project_name(dir),
        None => crate::project_name(cwd),
    }
}

/// Set for the `claude` that writes session summaries, so Commonshell's hooks
/// never run inside it (they would summarise the summary).
pub const HOOKS_OFF: &str = "CS_MEMORY_HOOKS_OFF";

/// Append a line to `memory.log`. Nothing secret is ever passed here.
pub fn log(cfg: &Config, msg: &str) {
    let _ = std::fs::create_dir_all(&cfg.home);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(cfg.log_path())
    {
        let _ = writeln!(
            f,
            "{} {msg}",
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        );
    }
}

/// Start `cs memory worker --phase <phase>` detached from the hook, so the
/// hook returns immediately and Claude Code never waits on it.
pub fn spawn_worker(cfg: &Config, cs_bin: &Path, phase: Phase) {
    let _ = std::fs::create_dir_all(&cfg.home);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(cfg.log_path());
    let mut cmd = Command::new(cs_bin);
    cmd.args([
        "memory",
        "worker",
        "--phase",
        if phase == Phase::Start {
            "start"
        } else {
            "end"
        },
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null());
    cs_core::platform::detach(&mut cmd);
    match log {
        Ok(f) => cmd.stderr(f),
        Err(_) => cmd.stderr(Stdio::null()),
    };
    if let Err(e) = cmd.spawn() {
        log_err(cfg, "spawn worker", &e.into());
    }
}

fn log_err(cfg: &Config, what: &str, e: &anyhow::Error) {
    log(cfg, &format!("{what}: {e:#}"));
}

fn context_output(event: &str, text: &str) -> String {
    json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}}).to_string()
}

pub fn session_start(cfg: &Config, input: &HookInput, cs_bin: &Path) -> Result<Option<String>> {
    // Sync (and its one LIST) only when a session really starts, not when one
    // is resumed (Commonshell resumes on every mode switch) or compacted.
    if matches!(input.source.as_deref(), None | Some("startup")) {
        spawn_worker(cfg, cs_bin, Phase::Start);
    }
    let ledger = Ledger::open(&cfg.ledger_path())?;
    crate::projects::saw(&ledger, &input.cwd())?;
    if !cfg.features.on(Feature::Recall) {
        return Ok(None);
    }
    // What the start digest serves belongs to the first turn (for grading).
    ledger.set_meta(&format!("started_at:{}", input.session_id), &stamp())?;
    let project = input.project();
    let query = format!(
        "{project}: how to build, test and work in this project; what worked and what failed"
    );
    let d = recall::digest_for(cfg, &ledger, &project, &query, "session", &[], Some(&input.session_id))?;
    log(
        cfg,
        &format!(
            "recall session {} project {project}: {:?}",
            input.session_id, d.source
        ),
    );
    save_shown(cfg, &input.session_id, &d.shown);
    Ok(Some(context_output("SessionStart", &d.text)))
}

/// What a session was shown (start digest and prompts), so each prompt's digest only
/// adds what is new.
fn shown_path(cfg: &Config, session_id: &str) -> PathBuf {
    cfg.cache_dir()
        .join("shown")
        .join(format!("{}.json", crate::config::sanitize_id(session_id)))
}

/// How long a session's shown list is kept after its last prompt.
const SHOWN_TTL: Duration = Duration::from_secs(2 * 86_400);

fn save_shown(cfg: &Config, session_id: &str, shown: &[String]) {
    if session_id.is_empty() {
        return;
    }
    let path = shown_path(cfg, session_id);
    let Some(dir) = path.parent() else { return };
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > SHOWN_TTL);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let r =
        std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, json!(shown).to_string()));
    if let Err(e) = r {
        log(cfg, &format!("could not save recall for {session_id}: {e}"));
    }
}

fn load_shown(cfg: &Config, session_id: &str) -> Vec<String> {
    std::fs::read_to_string(shown_path(cfg, session_id))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

/// Every prompt: grades for what the last turn served, learnings and research
/// for the task that this session wasn't shown yet (a long-lived tab gets new
/// tasks long after it started), then the user's guidance in the prompt is
/// kept for later tasks.
pub fn prompt_submit(cfg: &Config, input: &HookInput) -> Result<Option<String>> {
    let full = input.prompt.as_deref().unwrap_or_default();
    if input.session_id.is_empty() || full.trim().is_empty() {
        return Ok(None);
    }
    let sid = &input.session_id;
    let project = input.project();
    let ledger = match Ledger::open(&cfg.ledger_path()) {
        Ok(l) => l,
        // Never block the prompt on memory: say recall failed, and carry on.
        Err(e) => {
            log_err(cfg, "recall", &e);
            return Ok(Some(context_output(
                "UserPromptSubmit",
                &format!("Commonshell's learning memory could not be read ({e:#}); no learnings were recalled for this task."),
            )));
        }
    };
    let prompt: String = full.chars().take(500).collect();
    save_prompt(cfg, sid, &prompt);
    let at_key = format!("prompt_at:{sid}");
    // Only the user's own words grade a turn or give guidance: a background
    // agent's report arriving as a prompt says nothing about what was served,
    // so those turns are graded at the user's next prompt instead.
    let said = crate::guidance::typed(full);
    let prev = ledger.get_meta(&at_key)?;
    if !said.is_empty()
        && let Some(prev) = &prev
    {
        match crate::grading::on_prompt(&ledger, sid, &said, prev) {
            Ok(g) if !g.is_empty() => log(cfg, &format!("graded {sid}: {g:?}")),
            Ok(_) => {}
            Err(e) => log_err(cfg, "grading", &e),
        }
    }
    // The turn starts now; the first one also covers what the session start served.
    match (&prev, ledger.get_meta(&format!("started_at:{sid}"))?) {
        (Some(_), _) if said.is_empty() => {}
        (None, Some(start)) => ledger.set_meta(&at_key, &start)?,
        _ => ledger.set_meta(&at_key, &stamp())?,
    }
    let first = ledger.first_time(&format!("prompted:{sid}"))?;
    let mut seen = load_shown(cfg, sid);
    let mut parts: Vec<String> = Vec::new();
    if cfg.features.on(Feature::PromptRecall) {
        // Without a start digest (it failed, or the session predates this), the
        // first prompt gets a full one; later prompts only ever add what is new.
        let given = if seen.is_empty() && !first {
            vec![String::new()]
        } else {
            seen.clone()
        };
        match recall::digest_for(cfg, &ledger, &project, &format!("{project}: {prompt}"), "task", &given, Some(sid)) {
            Ok(d) => {
                log(cfg, &format!("recall task {sid} project {project}: {:?}, {} new, {} chars", d.source, d.shown.len(), d.text.chars().count()));
                seen.extend(d.shown);
                if !d.text.is_empty() {
                    parts.push(d.text);
                }
            }
            Err(e) => {
                log_err(cfg, "recall", &e);
                parts.push(format!("Commonshell's learning memory could not be searched ({e:#}); no learnings were recalled for this task."));
            }
        }
    }
    if cfg.features.on(Feature::Writeback) {
        match crate::guidance::capture(cfg, &ledger, &project, &said, sid) {
            Ok(c) if !c.added.is_empty() || !c.repeated.is_empty() => {
                log(cfg, &format!("guidance {sid} project {project}: {} kept, {} confirmed", c.added.len(), c.repeated.len()));
                // Not echoed back to the session that said it.
                seen.extend(c.added.into_iter().map(|e| e.text));
            }
            Ok(_) => {}
            Err(e) => log_err(cfg, "guidance", &e),
        }
    }
    if let Some(hint) = topic_change(cfg, sid, full, input.transcript_path.as_deref()) {
        parts.push(hint);
    }
    save_shown(cfg, sid, &seen);
    Ok((!parts.is_empty()).then(|| context_output("UserPromptSubmit", &parts.join("\n\n"))))
}

/// Below this likeness to every one of the last [`TOPIC_WINDOW`] prompts, a
/// prompt is on a new topic. Measured on 147 real prompts (MiniLM, best of the
/// 3 before): median 0.29, 10th percentile 0.12; under 0.10 they were mostly
/// real switches ("ensure mac won't sleep…" after UI work), with short
/// follow-ups ("I am okay with Rust code.") the misses.
pub const TOPIC_SHIFT: f32 = 0.10;
const TOPIC_WINDOW: usize = 3;
/// Only worth a fresh start when the session has this much to re-read (bytes of transcript).
const TOPIC_MIN_TRANSCRIPT: u64 = 400_000;

/// A one-line hint to start a fresh session, when the prompt changes topic in a long session.
fn topic_change(cfg: &Config, session: &str, prompt: &str, transcript: Option<&str>) -> Option<String> {
    if prompt.split_whitespace().count() < 5 {
        return None; // "yes", "go on": no topic of their own
    }
    // Claude Code's own continuation messages aren't topics either.
    let p = prompt.trim_start();
    if ["This session is being continued", "Your claude.ai usage limit", "[Request interrupted"].iter().any(|x| p.starts_with(x)) {
        return None;
    }
    let path = cfg.cache_dir().join("topic").join(format!("{}.json", crate::config::sanitize_id(session)));
    let mut recent: Vec<Vec<f32>> = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let v = cs_core::embed::embed(&prompt.chars().take(600).collect::<String>()).ok()?;
    let best = recent.iter().map(|r| cs_core::embed::cosine(r, &v)).fold(f32::MIN, f32::max);
    let long = transcript.and_then(|t| std::fs::metadata(t).ok()).is_some_and(|m| m.len() >= TOPIC_MIN_TRANSCRIPT);
    let shifted = recent.len() >= 2 && best < TOPIC_SHIFT;
    recent.push(v);
    if recent.len() > TOPIC_WINDOW {
        recent.remove(0);
    }
    if shifted {
        recent = recent.split_off(recent.len() - 1); // the new topic starts here
    }
    let _ = std::fs::create_dir_all(path.parent()?).and_then(|_| std::fs::write(&path, json!(recent).to_string()));
    (shifted && long).then(|| {
        log(cfg, &format!("topic change {session}: best likeness {best:.2}"));
        "This prompt looks unrelated to the earlier work in this session. If so, suggest to the user (in one line, \
at the end of your answer) that /clear or a new tab would start fresh with less context to re-read. Don't clear \
anything yourself."
            .to_string()
    })
}

/// The session's latest prompt, so a web lookup can be matched to the task it serves.
fn prompt_path(cfg: &Config, session_id: &str) -> PathBuf {
    cfg.cache_dir()
        .join("prompt")
        .join(format!("{}.txt", crate::config::sanitize_id(session_id)))
}

pub(crate) fn save_prompt(cfg: &Config, session_id: &str, prompt: &str) {
    let path = prompt_path(cfg, session_id);
    let r = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&path, prompt));
    if let Err(e) = r {
        log(cfg, &format!("could not save prompt for {session_id}: {e}"));
    }
}

/// What the session was last asked (see [`save_prompt`]).
pub fn last_prompt(cfg: &Config, session_id: &str) -> Option<String> {
    if session_id.is_empty() {
        return None;
    }
    std::fs::read_to_string(prompt_path(cfg, session_id))
        .ok()
        .filter(|p| !p.trim().is_empty())
}

/// `Stop` (a turn finished): keep the research and procedures it found right
/// away, rather than when the session ends (Commonshell tabs stay open for
/// days), grade what it served, and start the summary of the work since the
/// last one in the background when it needs an LLM.
pub fn turn_end(cfg: &Config, input: &HookInput, cs_bin: &Path) -> Result<()> {
    let Some(transcript) = input.transcript_path.as_deref().map(PathBuf::from) else {
        return Ok(());
    };
    if input.session_id.is_empty() || !transcript.is_file() {
        return Ok(());
    }
    let sid = &input.session_id;
    let ledger = Ledger::open(&cfg.ledger_path())?;
    let project = input.project();
    let raw = std::fs::read_to_string(&transcript)?;
    let text = crate::antigravity::normalize_transcript(&raw);
    let n = crate::research::store(&ledger, &crate::research::extract(&text, sid, Some(&project)))?;
    if n > 0 {
        log(cfg, &format!("research {sid}: {n} kept at turn end"));
    }
    if let Some(since) = ledger.get_meta(&format!("prompt_at:{sid}"))? {
        match crate::grading::on_turn_end(&ledger, sid, &since, &crate::grading::last_turn(&text)) {
            Ok(g) if !g.is_empty() => log(cfg, &format!("graded {sid}: {} correct at turn end", g.len())),
            Ok(_) => {}
            Err(e) => log_err(cfg, "grading", &e),
        }
        match crate::hints::grade_hints(&ledger, sid, &since) {
            Ok(g) if !g.is_empty() => log(cfg, &format!("graded {sid}: {} failure hint(s) correct (no repeat)", g.len())),
            Ok(_) => {}
            Err(e) => log_err(cfg, "grading", &e),
        }
    }
    if cfg.features.on(Feature::Writeback) {
        match writeback::keep_procedures(cfg, &ledger, sid, &text, &project) {
            Ok(p) if !p.is_empty() => log(cfg, &format!("procedures {sid}: {} kept (no LLM)", p.len())),
            Ok(_) => {}
            Err(e) => log_err(cfg, "procedures", &e),
        }
        if crate::llm::available(cfg) && writeback::needs_summary(&ledger, sid, &text, writeback::MIN_TURN_WORK)? {
            spawn_summary(cfg, cs_bin, sid, &transcript, &input.cwd());
        }
    }
    Ok(())
}

/// Start `cs memory summarise-turn` detached, so the turn ends at once.
fn spawn_summary(cfg: &Config, cs_bin: &Path, session_id: &str, transcript: &Path, cwd: &Path) {
    let log_file = OpenOptions::new().create(true).append(true).open(cfg.log_path());
    let mut cmd = Command::new(cs_bin);
    cmd.args(["memory", "summarise-turn", "--session", session_id])
        .arg("--transcript")
        .arg(transcript)
        .arg("--cwd")
        .arg(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    cs_core::platform::detach(&mut cmd);
    match log_file {
        Ok(f) => cmd.stderr(f),
        Err(_) => cmd.stderr(Stdio::null()),
    };
    if let Err(e) = cmd.spawn() {
        log_err(cfg, "spawn summary", &e.into());
    }
}

/// The background summary of a session's latest work.
pub fn summarise_turn(cfg: &Config, session_id: &str, transcript: &Path, cwd: &Path) -> Result<String> {
    let ledger = Ledger::open(&cfg.ledger_path())?;
    let eps = writeback::summarise_new(cfg, &ledger, session_id, transcript, cwd, writeback::MIN_TURN_WORK)?;
    let line = format!("summary {session_id}: {} learning(s)", eps.len());
    if !eps.is_empty() {
        log(cfg, &line);
    }
    Ok(line)
}

pub fn session_end(cfg: &Config, input: &HookInput, cs_bin: &Path) -> Result<()> {
    queue_end(
        cfg,
        &input.session_id,
        input.transcript_path.as_deref(),
        &input.cwd(),
    )?;
    spawn_worker(cfg, cs_bin, Phase::End);
    Ok(())
}

/// Queue a session for write-back, unless write-back is off (also called by the app when a tab closes,
/// in case Claude Code was stopped before its SessionEnd hook ran).
pub fn queue_end(
    cfg: &Config,
    session_id: &str,
    transcript: Option<&str>,
    cwd: &Path,
) -> Result<()> {
    if session_id.is_empty() || !cfg.features.on(Feature::Writeback) {
        return Ok(());
    }
    let transcript = transcript
        .map(PathBuf::from)
        .or_else(|| find_transcript(session_id))
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Ledger::open(&cfg.ledger_path())?.queue_writeback(
        session_id,
        &transcript,
        &cwd.display().to_string(),
    )
}

/// `~/.claude/projects/*/<id>.jsonl`, or an Antigravity brain transcript.
pub fn find_transcript(session_id: &str) -> Option<PathBuf> {
    if let Some(base) = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".claude")))
        .map(|d| d.join("projects"))
        && let Some(found) = std::fs::read_dir(base)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join(format!("{session_id}.jsonl")))
            .find(|p| p.is_file())
    {
        return Some(found);
    }
    crate::antigravity::find_transcript(session_id)
}

/// The background job. Each step is independent; a failure is logged and
/// the rest still runs. Returns a one-line report.
pub fn run_worker(cfg: &Config, phase: Phase) -> Result<String> {
    std::fs::create_dir_all(&cfg.home)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cfg.home.join("worker.lock"))?;
    lock.lock()?; // one job at a time; each step below is time-bounded
    let mut ledger = Ledger::open(&cfg.ledger_path())?;
    let mut notes = Vec::new();

    let ingest =
        |ledger: &Ledger, notes: &mut Vec<String>| match graphiti::ingest_pending(cfg, ledger) {
            Ok(r) if r == Default::default() => {}
            Ok(r) => notes.push(format!(
                "graph: sent {}, confirmed {}, {} still extracting, {} duplicate(s) removed",
                r.sent, r.confirmed, r.waiting, r.deduped
            )),
            Err(e) => notes.push(format!("graph ingestion queued: {e:#}")),
        };
    // Sync first: it is quick and bounded, and write-back only ever adds
    // private episodes, which are never uploaded.
    let report = sync::run(cfg, &mut ledger, phase);
    notes.push(format!("sync: {}", report.summary()));
    for w in ledger.pending_writebacks()? {
        let transcript = if w.transcript.is_empty() {
            find_transcript(&w.session_id)
        } else {
            Some(PathBuf::from(&w.transcript))
        };
        let Some(transcript) = transcript.filter(|t| t.is_file()) else {
            // A tab closed before Claude wrote anything never gets one: stop
            // retrying it on every job after a week.
            let stale = chrono::DateTime::parse_from_rfc3339(&w.queued_at)
                .is_ok_and(|t| chrono::Utc::now().signed_duration_since(t) > chrono::Duration::days(7));
            if stale {
                ledger.finish_writeback(&w.session_id)?;
                notes.push(format!("write-back {}: no transcript after a week, dropped", w.session_id));
            } else {
                notes.push(format!("write-back {}: no transcript yet", w.session_id));
            }
            continue;
        };
        // Research the session did, kept to offer instead of redoing it (no LLM).
        let project = crate::project_name(Path::new(&w.cwd));
        match crate::research::capture(&ledger, &transcript, &w.session_id, Some(&project)) {
            Ok(0) => {}
            Ok(n) => notes.push(format!("research {}: {n} kept", w.session_id)),
            Err(e) => notes.push(format!("research {}: {e:#}", w.session_id)),
        }
        match writeback::summarise_session(
            cfg,
            &ledger,
            &w.session_id,
            &transcript,
            Path::new(&w.cwd),
        ) {
            Ok(eps) => notes.push(format!(
                "write-back {}: {} episode(s)",
                w.session_id,
                eps.len()
            )),
            Err(e) => notes.push(format!("write-back {} queued: {e:#}", w.session_id)),
        }
    }

    // Upkeep: duplicates, stale learnings, topics, old research (no LLM).
    match crate::maintain::run(&ledger) {
        Ok(r) if r.duplicates + r.stale + r.research_dropped + r.unsaid > 0 => notes.push(format!(
            "upkeep: {} duplicate(s), {} stale, {} old research dropped, {} guidance the user never said retired",
            r.duplicates, r.stale, r.research_dropped, r.unsaid
        )),
        Ok(_) => {}
        Err(e) => notes.push(format!("upkeep: {e:#}")),
    }

    // With the graph off, episodes stay in the ledger until it is turned on.
    if cfg.features.on(Feature::MemoryGraph) {
        ingest(&ledger, &mut notes);
    }

    let line = format!("worker {phase:?}: {}", notes.join(" | "));
    log(cfg, &line);
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_store_never_blocks_a_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        std::fs::write(cfg.ledger_path(), b"not a database, just some bytes long enough to look like a page header").unwrap();
        let input = HookInput { session_id: "s".into(), prompt: Some("how do I notarize the app?".into()), cwd: Some("/x/app".into()), ..Default::default() };
        let out = prompt_submit(&cfg, &input).unwrap().unwrap();
        assert!(out.contains("could not be read") && out.contains("UserPromptSubmit"), "{out}");
    }

    #[test]
    fn a_background_agents_report_is_never_kept_as_guidance() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let prompt = |p: &str| HookInput { session_id: "s".into(), prompt: Some(p.into()), cwd: Some("/x/app".into()), ..Default::default() };
        let report = "<task-notification>\n<status>completed</status>\n<result>**Deploy order:** always deploy the phone app \
before the Mac release, never after it.</result>\n</task-notification>";
        prompt_submit(&cfg, &prompt(report)).unwrap();
        prompt_submit(&cfg, &prompt("Always run cargo clippy before you commit.")).unwrap();
        let kept: Vec<String> = Ledger::open(&cfg.ledger_path()).unwrap().all(None).unwrap().into_iter().map(|e| e.text).collect();
        assert_eq!(kept, vec![format!("{}Always run cargo clippy before you commit.", crate::guidance::PREFIX)]);
    }

    #[test]
    fn a_folder_outside_any_repo_keeps_the_session_project() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("sam");
        let repo = home.join("code/app");
        let stray = home.join(".commonshell/memory");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&stray).unwrap();
        assert_eq!(project_for(&stray, Some(&home)), "sam");
        assert_eq!(project_for(&repo.join("src"), Some(&home)), "app");
        assert_eq!(project_for(&stray, None), "memory");
    }
}
