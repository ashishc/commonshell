//! Usage counts for the Mac app, kept on this machine until the app sends them.
//!
//! Off until the person turns it on (Settings → General → Privacy). While it is
//! off nothing is recorded, sent or given an ID. Every event has a fixed name,
//! and its props are either bucket labels or values from a fixed list, so no prompt,
//! path, name or learning text can reach the outbox. The
//! desktop app sends the outbox to Analite (`apps/desktop/src-tauri/src/telemetry.rs`).
//! The CLI and the desktop share this outbox, so either one may record.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::config::data_dir;

/// Holds the person's yes: `{"opted_in": true}`. Anything else is a no, and so is what
/// the old on-by-default switch saved here (`{"enabled": …}`): that wasn't an opt-in.
const CONSENT_FILE: &str = "telemetry.json";
const OUTBOX_FILE: &str = "telemetry/outbox.jsonl";
/// Held while the outbox is changed, so two processes never overwrite each other's change.
const LOCK_FILE: &str = "telemetry/outbox.lock";
/// How long to wait for another process's change, which takes milliseconds. Never without
/// end: a count is also recorded from the panic hook, where the lock may be held already.
const LOCK_WAIT: Duration = Duration::from_secs(2);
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
/// Which coding agent a session runs: Claude Code, a built-in engine, a plain shell or a
/// custom command. An agent added in settings is `other`, so its name never leaves.
const AGENTS: &[&str] = &["claude", "antigravity", "opencode", "kiro", "codex", "grok", "shell", "command", "other"];
/// What was paired with this Mac: the phone web app (sessions only) or a device that syncs.
const DEVICES: &[&str] = &["web_app", "device"];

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
    /// A new session (tab) was opened, here or from a phone. Restarts, mode switches,
    /// restored and reopened tabs are not new. `agent` is one of `AGENTS`; `memory` is
    /// whether it is a Commonshell agent session (learning memory wired in).
    SessionStarted { agent: &'static str, memory: bool },
    /// An earlier session was picked up again: a tab restored from the last run started,
    /// or a closed one was reopened. `agent` is one of `AGENTS`.
    SessionResumed { agent: &'static str },
    /// A new session's agent could not be launched (CLI missing, bad folder…). Also
    /// counted in `session_started`. `agent` is one of `AGENTS`.
    SessionStartFailed { agent: &'static str },
    /// A phone, web app or other device finished pairing with this Mac. `device` is one of `DEVICES`.
    DevicePaired { device: &'static str },
    /// The app hit a panic and is about to stop. Nothing about the panic is sent.
    AppCrashed,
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
            Event::SessionStarted { .. } => "session_started",
            Event::SessionResumed { .. } => "session_resumed",
            Event::SessionStartFailed { .. } => "session_start_failed",
            Event::DevicePaired { .. } => "device_paired",
            Event::AppCrashed => "app_crashed",
            Event::TurnFinished { .. } => "turn_finished",
            Event::LearningFlagged { .. } => "learning_flagged",
            Event::TeamCreated => "team_created",
            Event::TeamJoined => "team_joined",
        }
    }

    /// The props, or None when a value is outside its fixed list.
    pub fn props(&self) -> Option<Value> {
        Some(match *self {
            Event::AppOpened | Event::ResearchReused | Event::TeamCreated | Event::TeamJoined | Event::AppCrashed => {
                json!({})
            }
            Event::SessionStarted { agent, memory } => {
                if !AGENTS.contains(&agent) {
                    return None;
                }
                json!({ "agent": agent, "memory": memory })
            }
            Event::SessionResumed { agent } | Event::SessionStartFailed { agent } => {
                if !AGENTS.contains(&agent) {
                    return None;
                }
                json!({ "agent": agent })
            }
            Event::DevicePaired { device } => {
                if !DEVICES.contains(&device) {
                    return None;
                }
                json!({ "device": device })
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

/// The agent label for a session: the fixed `&'static str` for a known agent, `other`
/// for one added in settings. Never returns the caller's text.
pub fn agent(name: &str) -> &'static str {
    AGENTS.iter().copied().find(|a| *a == name).unwrap_or("other")
}

/// The panel name, if the app reports it. Returns the fixed `&'static str`, never the caller's text.
pub fn panel(name: &str) -> Option<&'static str> {
    PANELS.iter().copied().find(|p| *p == name)
}

fn outbox_path(dir: &Path) -> PathBuf {
    dir.join(OUTBOX_FILE)
}

/// This install's ID: 32 random hex characters, made the first time it's needed and
/// kept in `dir`. Nothing about the machine, the person, an account or a team goes
/// into it; it only lets Analite count distinct installs and how long they stay.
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

/// True once the person has turned usage counts on.
pub fn enabled_in(dir: &Path) -> bool {
    fs::read(dir.join(CONSENT_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|v| v["opted_in"] == json!(true))
}

/// Run `change` while no other process (or thread) changes the outbox. The app, each `cs`
/// command and agent hook write it, and trimming or dropping sent events rewrites the
/// whole file: without this, an event added in between is lost.
fn with_outbox_lock<T>(dir: &Path, change: impl FnOnce() -> Result<T>) -> Result<T> {
    let path = dir.join(LOCK_FILE);
    fs::create_dir_all(path.parent().unwrap_or(dir))?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
    let give_up = Instant::now() + LOCK_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if Instant::now() < give_up => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(fs::TryLockError::WouldBlock) => bail!("the usage counts are in use by another process"),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    // Closing the file releases the lock.
    change()
}

/// Turn usage counts on or off. Off also forgets the install ID and what was waiting to be sent.
pub fn set_enabled_in(dir: &Path, on: bool) -> Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join(CONSENT_FILE), json!({ "opted_in": on }).to_string())?;
    // Never counted: nothing to forget, and no folder to make.
    if on || !outbox_path(dir).parent().is_some_and(Path::exists) {
        return Ok(());
    }
    let forget = || {
        for file in [OUTBOX_FILE, INSTALL_ID_FILE] {
            match fs::remove_file(dir.join(file)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    };
    // Turning it off must forget even when the lock can't be had.
    with_outbox_lock(dir, forget).or_else(|_| forget())
}

/// Store one event for sending. Does nothing unless usage counts are on.
pub fn record_in(dir: &Path, event: Event) -> Result<()> {
    if !enabled_in(dir) {
        return Ok(());
    }
    let Some(props) = event.props() else {
        return Ok(());
    };
    let line = json!({ "e": event.name(), "ep": props.to_string() }).to_string();
    let path = outbox_path(dir);
    with_outbox_lock(dir, || {
        // Turned off while waiting for the lock: keep nothing.
        if !enabled_in(dir) {
            return Ok(());
        }
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&path)?;
        writeln!(file, "{line}")?;
        drop(file);
        trim(&path)
    })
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
    with_outbox_lock(dir, || {
        // Turned off while they were being sent: the outbox is already gone.
        if !path.exists() {
            return Ok(());
        }
        let lines = read_lines(&path)?;
        write_lines(&path, &lines[n.min(lines.len())..])
    })
}

/// Record an event in the app's data folder. Failures are ignored: counting must never break the work it counts.
pub fn record(event: Event) {
    if let Ok(dir) = data_dir() {
        let _ = record_in(&dir, event);
    }
}

pub fn enabled() -> bool {
    data_dir().is_ok_and(|dir| enabled_in(&dir))
}

pub fn set_enabled(on: bool) -> Result<()> {
    set_enabled_in(&data_dir()?, on)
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

    /// A data folder where the person turned usage counts on.
    fn dir() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        set_enabled_in(d.path(), true).unwrap();
        d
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
    fn nothing_is_counted_until_the_person_turns_it_on() {
        let d = tempfile::tempdir().unwrap();
        // Never asked; what the old on-by-default switch saved; a broken file.
        for saved in [None, Some(r#"{"enabled":true}"#), Some(r#"{"enabled":false}"#), Some("{")] {
            if let Some(text) = saved {
                fs::write(d.path().join(CONSENT_FILE), text).unwrap();
            }
            assert!(!enabled_in(d.path()), "{saved:?}");
            record_in(d.path(), Event::AppOpened).unwrap();
            assert!(!d.path().join("telemetry").exists(), "nothing is written: {saved:?}");
        }
        set_enabled_in(d.path(), true).unwrap();
        record_in(d.path(), Event::AppOpened).unwrap();
        assert_eq!(pending_in(d.path()).unwrap().len(), 1);
    }

    #[test]
    fn turning_it_off_forgets_the_id_and_what_was_waiting() {
        let d = dir();
        let id = install_id_in(d.path()).unwrap();
        record_in(d.path(), Event::AppOpened).unwrap();
        set_enabled_in(d.path(), false).unwrap();
        assert!(!d.path().join(OUTBOX_FILE).exists() && !d.path().join(INSTALL_ID_FILE).exists());
        record_in(d.path(), Event::AppOpened).unwrap();
        assert!(pending_in(d.path()).unwrap().is_empty());
        set_enabled_in(d.path(), true).unwrap();
        assert_ne!(install_id_in(d.path()).unwrap(), id, "a new ID after turning it on again");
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
        record_in(d.path(), Event::LearningRecorded { kind: "not a kind" }).unwrap();
        assert!(pending_in(d.path()).unwrap().is_empty());
    }

    #[test]
    fn the_session_and_team_events_carry_only_their_fixed_values() {
        assert_eq!(Event::TurnFinished { outcome: "done" }.props().unwrap()["outcome"], "done");
        assert!(Event::TurnFinished { outcome: "crashed in /Users/x" }.props().is_none());
        assert_eq!(Event::LearningFlagged { reason: "wrong" }.props().unwrap()["reason"], "wrong");
        assert!(Event::LearningFlagged { reason: "outdated" }.props().is_none());
        assert_eq!(Event::SessionStarted { agent: "claude", memory: true }.name(), "session_started");
        assert_eq!(Event::TeamJoined.props().unwrap(), json!({}));
    }

    #[test]
    fn session_events_carry_only_a_fixed_agent_label() {
        assert_eq!(
            Event::SessionStarted { agent: "codex", memory: false }.props().unwrap(),
            json!({ "agent": "codex", "memory": false })
        );
        assert_eq!(Event::SessionResumed { agent: "shell" }.props().unwrap(), json!({ "agent": "shell" }));
        assert_eq!(Event::SessionStartFailed { agent: "kiro" }.name(), "session_start_failed");
        // A name outside the list never reaches the outbox.
        assert!(Event::SessionStarted { agent: "my-secret-agent", memory: true }.props().is_none());
        assert!(Event::SessionResumed { agent: "/Users/x/bin/agent" }.props().is_none());
        // An agent added in settings is counted as `other`, never by its name.
        assert_eq!(agent("claude"), "claude");
        assert_eq!(agent("grok"), "grok");
        assert_eq!(agent("acme-internal"), "other");
    }

    #[test]
    fn pairing_and_crash_events_carry_only_fixed_values() {
        assert_eq!(Event::DevicePaired { device: "web_app" }.props().unwrap(), json!({ "device": "web_app" }));
        assert!(Event::DevicePaired { device: "My iPhone" }.props().is_none());
        assert_eq!(Event::AppCrashed.name(), "app_crashed");
        assert_eq!(Event::AppCrashed.props().unwrap(), json!({}));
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
        for _ in 0..(MAX_QUEUED + 5) {
            record_in(d.path(), Event::AppOpened).unwrap();
        }
        assert_eq!(pending_in(d.path()).unwrap().len(), MAX_QUEUED);
    }

    #[test]
    fn sent_events_are_forgotten_from_the_front() {
        let d = dir();
        record_in(d.path(), Event::AppOpened).unwrap();
        record_in(d.path(), Event::ResearchReused).unwrap();
        record_in(d.path(), Event::AppOpened).unwrap();
        drop_sent_in(d.path(), 2).unwrap();
        let left = pending_in(d.path()).unwrap();
        assert_eq!(left.len(), 1);
        assert!(left[0].contains("app_opened"));
    }

    /// Not a test by itself: the other process of the test below, which runs this test
    /// binary again with `CS_TEST_OUTBOX` set to the data folder.
    #[test]
    #[ignore = "run by events_from_other_processes_survive_a_send"]
    fn child_records_events() {
        let Some(dir) = std::env::var_os("CS_TEST_OUTBOX") else { return };
        for _ in 0..150 {
            record_in(Path::new(&dir), Event::ResearchReused).unwrap();
        }
    }

    #[test]
    fn events_from_other_processes_survive_a_send() {
        let d = dir();
        for _ in 0..200 {
            record_in(d.path(), Event::AppOpened).unwrap();
        }
        let mut children: Vec<_> = (0..3)
            .map(|_| {
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--ignored", "--exact", "telemetry::tests::child_records_events"])
                    .env("CS_TEST_OUTBOX", d.path())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        // The sender, forgetting what it sent while the others record.
        for _ in 0..200 {
            drop_sent_in(d.path(), 1).unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        for child in &mut children {
            assert!(child.wait().unwrap().success());
        }
        let left = pending_in(d.path()).unwrap();
        assert_eq!(left.iter().filter(|l| l.contains("research_reused")).count(), 450, "none lost");
        assert_eq!(left.len(), 450, "and every sent event is gone");
    }

    #[test]
    fn a_lock_held_by_someone_else_is_given_up_on_not_waited_for_forever() {
        let d = dir();
        record_in(d.path(), Event::AppOpened).unwrap();
        let held = fs::OpenOptions::new().write(true).open(d.path().join(LOCK_FILE)).unwrap();
        held.lock().unwrap();
        assert!(record_in(d.path(), Event::AppCrashed).is_err());
        // Turning it off still forgets everything.
        set_enabled_in(d.path(), false).unwrap();
        assert!(!d.path().join(OUTBOX_FILE).exists() && !d.path().join(INSTALL_ID_FILE).exists());
    }

    #[test]
    fn forgetting_sent_events_after_turning_off_brings_nothing_back() {
        let d = dir();
        record_in(d.path(), Event::AppOpened).unwrap();
        set_enabled_in(d.path(), false).unwrap();
        drop_sent_in(d.path(), 1).unwrap();
        assert!(!d.path().join(OUTBOX_FILE).exists());
    }
}
