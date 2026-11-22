//! Usage counts for the Mac app, kept on this machine until the app sends them.
//!
//! Counting is on by default, and the person can switch it off (`set_enabled`). Every event has
//! a fixed name, and its props are either bucket labels or values from a fixed
//! list, so no prompt, path, name or learning text can reach the outbox. The
//! desktop app sends the outbox to Analite (`apps/desktop/src-tauri/src/telemetry.rs`).
//! The CLI and the desktop share this outbox, so either one may record.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::data_dir;

const CONSENT_FILE: &str = "telemetry.json";
const OUTBOX_FILE: &str = "telemetry/outbox.jsonl";
/// The random install ID sent with every count, so Analite can tell installs apart.
const INSTALL_ID_FILE: &str = "telemetry/install-id";

/// Most events kept while the app is closed or offline. The oldest go first.
pub const MAX_QUEUED: usize = 1_000;

/// Learning kinds (`cs_memory::Kind::as_str`), the only values `learning_recorded` carries.
const LEARNING_KINDS: &[&str] = &["worked", "failed", "decision", "environment", "note", "procedure"];
/// Panels the app reports. Anything else is dropped.
const PANELS: &[&str] = &["sessions", "schedule", "memory", "knowledge", "library", "team", "settings"];
/// How a turn ended: `done` (the agent finished), `exited` (the session closed mid-turn).
const TURN_OUTCOMES: &[&str] = &["done", "exited"];
/// Why a learning was flagged. Only a wrong learning is counted for now.
const FLAG_REASONS: &[&str] = &["wrong"];

#[derive(Serialize, Deserialize)]
struct Consent {
    enabled: bool,
}

/// One thing worth counting. Props are fixed values, so nothing free-form can be stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The app started.
    AppOpened,
    /// A learning was stored. `kind` is one of `LEARNING_KINDS`.
    LearningRecorded { kind: &'static str },
    /// Learnings were given to an agent. Counted in buckets.
    RecallServed { learnings: usize },
    /// A stored research answer was used in place of a web search.
    ResearchReused,
    /// A browser test finished.
    MicrobrowserRun { passed: bool },
    /// A panel was opened. `panel` is one of `PANELS`.
    PanelViewed { panel: &'static str },
    /// A coding-agent session started (or restarted).
    SessionStarted,
    /// An agent turn ended. `outcome` is one of `TURN_OUTCOMES`.
    TurnFinished { outcome: &'static str },
    /// A learning was graded wrong. `reason` is one of `FLAG_REASONS`.
    LearningFlagged { reason: &'static str },
    /// A team was created on this machine.
    TeamCreated,
    /// This machine joined a team with an invite.
    TeamJoined,
}

impl Event {
    pub fn name(&self) -> &'static str {
        match self {
            Event::AppOpened => "app_opened",
            Event::LearningRecorded { .. } => "learning_recorded",
            Event::RecallServed { .. } => "recall_served",
            Event::ResearchReused => "research_reused",
            Event::MicrobrowserRun { .. } => "microbrowser_run",
            Event::PanelViewed { .. } => "panel_viewed",
            Event::SessionStarted => "session_started",
            Event::TurnFinished { .. } => "turn_finished",
            Event::LearningFlagged { .. } => "learning_flagged",
            Event::TeamCreated => "team_created",
            Event::TeamJoined => "team_joined",
        }
    }

    /// The props, or None when a value is outside its fixed list.
    pub fn props(&self) -> Option<Value> {
        Some(match *self {
            Event::AppOpened | Event::ResearchReused | Event::SessionStarted | Event::TeamCreated | Event::TeamJoined => {
                json!({})
            }
            Event::TurnFinished { outcome } => {
                if !TURN_OUTCOMES.contains(&outcome) {
                    return None;
                }
                json!({ "outcome": outcome })
            }
            Event::LearningFlagged { reason } => {
                if !FLAG_REASONS.contains(&reason) {
                    return None;
                }
                json!({ "reason": reason })
            }
            Event::LearningRecorded { kind } => {
                if !LEARNING_KINDS.contains(&kind) {
                    return None;
                }
                json!({ "kind": kind })
            }
            Event::RecallServed { learnings } => json!({ "learnings": bucket(learnings) }),
            Event::MicrobrowserRun { passed } => json!({ "outcome": if passed { "pass" } else { "fail" } }),
            Event::PanelViewed { panel } => {
                if !PANELS.contains(&panel) {
                    return None;
                }
                json!({ "panel": panel })
            }
        })
    }
}

/// Counts are sent as ranges, so the exact amount of someone's work never leaves the machine.
pub fn bucket(n: usize) -> &'static str {
    match n {
        0 => "0",
        1..=5 => "1-5",
        6..=20 => "6-20",
        _ => "21+",
    }
}

/// The panel name, if the app reports it. Returns the fixed `&'static str`, never the caller's text.
pub fn panel(name: &str) -> Option<&'static str> {
    PANELS.iter().copied().find(|p| *p == name)
}

fn consent_path(dir: &Path) -> PathBuf {
    dir.join(CONSENT_FILE)
}

fn outbox_path(dir: &Path) -> PathBuf {
    dir.join(OUTBOX_FILE)
}

/// Whether counts are recorded and sent. On unless the person has switched them off.
pub fn enabled_in(dir: &Path) -> bool {
    match fs::read_to_string(consent_path(dir)) {
        Ok(s) => serde_json::from_str::<Consent>(&s).map(|c| c.enabled).unwrap_or(true),
        Err(_) => true,
    }
}

/// Save the choice. Switching counting off also clears what is waiting to be sent.
pub fn set_enabled_in(dir: &Path, on: bool) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    fs::write(consent_path(dir), serde_json::to_string(&Consent { enabled: on })?)?;
    if !on {
        let _ = fs::remove_file(outbox_path(dir));
        // A new ID after switching back on, so counts from before and after can't be linked.
        let _ = fs::remove_file(dir.join(INSTALL_ID_FILE));
    }
    Ok(())
}

/// This install's ID: 32 random hex characters, made the first time it's needed and
/// kept in `dir`. Nothing about the machine, the person, an account or a team goes
/// into it; it only lets Analite count distinct installs and how long they stay.
/// Switching counting off deletes it.
pub fn install_id_in(dir: &Path) -> Result<String> {
    let path = dir.join(INSTALL_ID_FILE);
    if let Ok(id) = fs::read_to_string(&path) {
        let id = id.trim();
        if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(id.to_string());
        }
    }
    use rand::RngExt;
    let bytes: [u8; 16] = rand::rng().random();
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    fs::create_dir_all(path.parent().unwrap_or(dir))?;
    fs::write(&path, &id)?;
    Ok(id)
}

/// Store one event for sending. Does nothing unless counting is on.
pub fn record_in(dir: &Path, event: Event) -> Result<()> {
    if !enabled_in(dir) {
        return Ok(());
    }
    let Some(props) = event.props() else {
        return Ok(());
    };
    let line = json!({ "e": event.name(), "ep": props.to_string() }).to_string();
    let path = outbox_path(dir);
    fs::create_dir_all(path.parent().unwrap_or(dir))?;
    let mut file = fs::OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(file, "{line}")?;
    drop(file);
    trim(&path)
}

/// Keep only the newest `MAX_QUEUED` lines.
fn trim(path: &Path) -> Result<()> {
    let lines = read_lines(path)?;
    if lines.len() > MAX_QUEUED {
        write_lines(path, &lines[lines.len() - MAX_QUEUED..])?;
    }
    Ok(())
}

fn read_lines(path: &Path) -> Result<Vec<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn write_lines(path: &Path, lines: &[String]) -> Result<()> {
    let tmp = path.with_extension("jsonl.tmp");
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Events waiting to be sent, oldest first, each as its JSON line.
pub fn pending_in(dir: &Path) -> Result<Vec<String>> {
    read_lines(&outbox_path(dir))
}

/// Forget the first `n` pending events, once they have been sent.
pub fn drop_sent_in(dir: &Path, n: usize) -> Result<()> {
    let path = outbox_path(dir);
    let lines = read_lines(&path)?;
    write_lines(&path, &lines[n.min(lines.len())..])
}

pub fn enabled() -> bool {
    data_dir().is_ok_and(|d| enabled_in(&d))
}

pub fn set_enabled(on: bool) -> Result<()> {
    set_enabled_in(&data_dir()?, on)
}

/// Record an event in the app's data folder. Failures are ignored: counting must never break the work it counts.
pub fn record(event: Event) {
    if let Ok(dir) = data_dir() {
        let _ = record_in(&dir, event);
    }
}

pub fn pending() -> Result<Vec<String>> {
    pending_in(&data_dir()?)
}

pub fn drop_sent(n: usize) -> Result<()> {
    drop_sent_in(&data_dir()?, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn an_install_keeps_one_random_id() {
        let d = dir();
        let id = install_id_in(d.path()).unwrap();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(install_id_in(d.path()).unwrap(), id, "the same ID on every send");
        assert_ne!(install_id_in(dir().path()).unwrap(), id, "another install gets another ID");
    }

    #[test]
    fn switching_counting_off_forgets_the_id() {
        let d = dir();
        let first = install_id_in(d.path()).unwrap();
        set_enabled_in(d.path(), false).unwrap();
        assert!(!d.path().join(INSTALL_ID_FILE).exists());
        set_enabled_in(d.path(), true).unwrap();
        assert_ne!(install_id_in(d.path()).unwrap(), first);
    }

    #[test]
    fn counting_is_on_until_the_person_switches_it_off() {
        let d = dir();
        assert!(enabled_in(d.path()));
        record_in(d.path(), Event::AppOpened).unwrap();
        assert_eq!(pending_in(d.path()).unwrap().len(), 1);
    }

    #[test]
    fn switching_off_stops_counting_and_clears_what_is_waiting() {
        let d = dir();
        record_in(d.path(), Event::AppOpened).unwrap();
        set_enabled_in(d.path(), false).unwrap();
        assert!(!enabled_in(d.path()));
        assert!(pending_in(d.path()).unwrap().is_empty());

        record_in(d.path(), Event::AppOpened).unwrap();
        assert!(pending_in(d.path()).unwrap().is_empty());

        set_enabled_in(d.path(), true).unwrap();
        record_in(d.path(), Event::AppOpened).unwrap();
        assert_eq!(pending_in(d.path()).unwrap().len(), 1);
    }

    #[test]
    fn events_carry_only_fixed_values() {
        let d = dir();
        record_in(d.path(), Event::LearningRecorded { kind: "failed" }).unwrap();
        record_in(d.path(), Event::PanelViewed { panel: "knowledge" }).unwrap();
        record_in(d.path(), Event::MicrobrowserRun { passed: false }).unwrap();
        record_in(d.path(), Event::RecallServed { learnings: 7 }).unwrap();

        let lines = pending_in(d.path()).unwrap();
        let parsed: Vec<Value> = lines.iter().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(parsed[0]["e"], "learning_recorded");
        assert_eq!(parsed[0]["ep"], r#"{"kind":"failed"}"#);
        assert_eq!(parsed[1]["ep"], r#"{"panel":"knowledge"}"#);
        assert_eq!(parsed[2]["ep"], r#"{"outcome":"fail"}"#);
        assert_eq!(parsed[3]["ep"], r#"{"learnings":"6-20"}"#);
    }

    #[test]
    fn values_outside_the_fixed_lists_are_dropped() {
        assert!(Event::LearningRecorded { kind: "my secret" }.props().is_none());
        assert!(Event::PanelViewed { panel: "/Users/someone" }.props().is_none());
        assert_eq!(panel("settings"), Some("settings"));
        assert_eq!(panel("~/secret"), None);

        let d = dir();
        set_enabled_in(d.path(), true).unwrap();
        record_in(d.path(), Event::LearningRecorded { kind: "not a kind" }).unwrap();
        assert!(pending_in(d.path()).unwrap().is_empty());
    }

    #[test]
    fn the_session_and_team_events_carry_only_their_fixed_values() {
        assert_eq!(Event::TurnFinished { outcome: "done" }.props().unwrap()["outcome"], "done");
        assert!(Event::TurnFinished { outcome: "crashed in /Users/x" }.props().is_none());
        assert_eq!(Event::LearningFlagged { reason: "wrong" }.props().unwrap()["reason"], "wrong");
        assert!(Event::LearningFlagged { reason: "outdated" }.props().is_none());
        assert_eq!(Event::SessionStarted.name(), "session_started");
        assert_eq!(Event::TeamJoined.props().unwrap(), json!({}));
    }

    #[test]
    fn buckets_cover_every_count() {
        assert_eq!(bucket(0), "0");
        assert_eq!(bucket(1), "1-5");
        assert_eq!(bucket(5), "1-5");
        assert_eq!(bucket(6), "6-20");
        assert_eq!(bucket(20), "6-20");
        assert_eq!(bucket(21), "21+");
    }

    #[test]
    fn the_outbox_keeps_only_the_newest_events() {
        let d = dir();
        set_enabled_in(d.path(), true).unwrap();
        for _ in 0..(MAX_QUEUED + 5) {
            record_in(d.path(), Event::AppOpened).unwrap();
        }
        assert_eq!(pending_in(d.path()).unwrap().len(), MAX_QUEUED);
    }

    #[test]
    fn sent_events_are_forgotten_from_the_front() {
        let d = dir();
        set_enabled_in(d.path(), true).unwrap();
        record_in(d.path(), Event::AppOpened).unwrap();
        record_in(d.path(), Event::ResearchReused).unwrap();
        record_in(d.path(), Event::AppOpened).unwrap();
        drop_sent_in(d.path(), 2).unwrap();
        let left = pending_in(d.path()).unwrap();
        assert_eq!(left.len(), 1);
        assert!(left[0].contains("app_opened"));
    }
}
