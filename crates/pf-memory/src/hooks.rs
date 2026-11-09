//! Claude Code hooks, and the background job they start.
//!
//! - `SessionStart`: start the background job (pull, push leftovers, write
//!   back earlier sessions), then print the recall digest. Never waits on the network:
//!   the digest has its own time budget and falls back to the cache.
//! - `UserPromptSubmit` (first prompt only): a digest for the task itself.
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
}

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

/// Start `pf memory worker --phase <phase>` detached from the hook, so the
/// hook returns immediately and Claude Code never waits on it.
pub fn spawn_worker(cfg: &Config, pf_bin: &Path, phase: Phase) {
    use std::os::unix::process::CommandExt;
    let _ = std::fs::create_dir_all(&cfg.home);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(cfg.log_path());
    let mut cmd = Command::new(pf_bin);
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
    .stdout(Stdio::null())
    .process_group(0);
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

pub fn session_start(cfg: &Config, input: &HookInput, pf_bin: &Path) -> Result<Option<String>> {
    // Sync (and its one LIST) only when a session really starts, not when one
    // is resumed (Pathfinder resumes on every mode switch) or compacted.
    if matches!(input.source.as_deref(), None | Some("startup")) {
        spawn_worker(cfg, pf_bin, Phase::Start);
    }
    if !cfg.features.on(Feature::Recall) {
        return Ok(None);
    }
    let ledger = Ledger::open(&cfg.ledger_path())?;
    let project = crate::project_name(&input.cwd());
    let query = format!(
        "{project}: how to build, test and work in this project; what worked and what failed"
    );
    let d = recall::digest(cfg, &ledger, &project, &query, "session", &[])?;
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

/// What a session's start digest listed, so the first prompt's digest only
/// adds what is new.
fn shown_path(cfg: &Config, session_id: &str) -> PathBuf {
    cfg.cache_dir()
        .join("shown")
        .join(format!("{}.json", crate::config::sanitize_id(session_id)))
}

/// How long a session's shown list is kept (it is only read by the first prompt).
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

/// Only the first prompt of a session gets a digest.
pub fn prompt_submit(cfg: &Config, input: &HookInput) -> Result<Option<String>> {
    if !cfg.features.on(Feature::PromptRecall) {
        return Ok(None);
    }
    let ledger = Ledger::open(&cfg.ledger_path())?;
    if input.session_id.is_empty()
        || !ledger.first_time(&format!("prompted:{}", input.session_id))?
    {
        return Ok(None);
    }
    let prompt: String = input
        .prompt
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(500)
        .collect();
    if prompt.trim().is_empty() {
        return Ok(None);
    }
    let project = crate::project_name(&input.cwd());
    // Without a start digest (it failed, or the session predates this), the
    // first prompt gets a full one.
    let seen = load_shown(cfg, &input.session_id);
    let d = recall::digest(
        cfg,
        &ledger,
        &project,
        &format!("{project}: {prompt}"),
        "task",
        &seen,
    )?;
    log(
        cfg,
        &format!(
            "recall task {} project {project}: {:?}, {} new",
            input.session_id,
            d.source,
            d.shown.len()
        ),
    );
    if d.text.is_empty() {
        return Ok(None);
    }
    Ok(Some(context_output("UserPromptSubmit", &d.text)))
}

pub fn session_end(cfg: &Config, input: &HookInput, pf_bin: &Path) -> Result<()> {
    queue_end(
        cfg,
        &input.session_id,
        input.transcript_path.as_deref(),
        &input.cwd(),
    )?;
    spawn_worker(cfg, pf_bin, Phase::End);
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

/// `~/.claude/projects/*/<id>.jsonl`
pub fn find_transcript(session_id: &str) -> Option<PathBuf> {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".claude")))?
        .join("projects");
    std::fs::read_dir(base)
        .ok()?
        .flatten()
        .map(|d| d.path().join(format!("{session_id}.jsonl")))
        .find(|p| p.is_file())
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
            notes.push(format!("write-back {}: no transcript yet", w.session_id));
            continue;
        };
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

    // With the graph off, episodes stay in the ledger until it is turned on.
    if cfg.features.on(Feature::MemoryGraph) {
        ingest(&ledger, &mut notes);
    }

    let line = format!("worker {phase:?}: {}", notes.join(" | "));
    log(cfg, &line);
    Ok(line)
}
