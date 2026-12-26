//! Sends the usage counts the app has recorded (`cs_core::telemetry`) to Analite.
//! Off until the person turns usage counts on in Settings, and it stops when they turn
//! them off. Only the fixed events in that module are ever in the outbox, so this file
//! only moves them and adds the app version, platform and device type.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use cs_core::telemetry::{self, Event};
use cs_session::{SessionEvent, Status, Usage};
use serde_json::{Value, json};

/// The last status each session reported, so a change can be told apart from a repeat.
static LAST_STATUS: LazyLock<Mutex<HashMap<String, Status>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// What a status change counts as, given the session's previous status. A session
/// starting is not counted here: `Starting` also follows every restart, mode switch and
/// restored tab, so `cs_session::Manager` counts new and resumed sessions itself.
fn event_for(before: Option<Status>, now: Status) -> Option<Event> {
    let mid_turn = matches!(before, Some(Status::Busy | Status::Waiting));
    match now {
        Status::Ready if mid_turn => Some(Event::TurnFinished { outcome: "done" }),
        Status::Exited if mid_turn => Some(Event::TurnFinished { outcome: "exited" }),
        _ => None,
    }
}

/// The usage count for what `cs_session` reports about sessions.
fn session_event(usage: Usage) -> Event {
    match usage {
        Usage::Started { agent, memory } => Event::SessionStarted { agent: telemetry::agent(agent), memory },
        Usage::Resumed { agent } => Event::SessionResumed { agent: telemetry::agent(agent) },
        Usage::StartFailed { agent } => Event::SessionStartFailed { agent: telemetry::agent(agent) },
    }
}

/// Count a turn ending. Called for every session event.
pub fn observe(event: &SessionEvent) {
    let SessionEvent::Status { id, status, .. } = event else { return };
    let Ok(mut last) = LAST_STATUS.lock() else { return };
    let before = if *status == Status::Exited { last.remove(id) } else { last.insert(id.clone(), *status) };
    if let Some(event) = event_for(before, *status) {
        telemetry::record(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_going_to_starting_is_not_a_new_session() {
        // Restarts and restored tabs pass through Starting too; cs_session counts sessions.
        assert_eq!(event_for(None, Status::Starting), None);
        assert_eq!(event_for(Some(Status::Exited), Status::Starting), None);
        assert_eq!(event_for(Some(Status::Ready), Status::Ready), None);
    }

    #[test]
    fn session_counts_keep_their_agent_label() {
        assert_eq!(
            session_event(Usage::Started { agent: "codex", memory: true }),
            Event::SessionStarted { agent: "codex", memory: true }
        );
        assert_eq!(session_event(Usage::Resumed { agent: "shell" }), Event::SessionResumed { agent: "shell" });
        assert_eq!(session_event(Usage::StartFailed { agent: "other" }), Event::SessionStartFailed { agent: "other" });
        for usage in [Usage::Started { agent: "claude", memory: false }, Usage::Resumed { agent: "kiro" }] {
            assert!(session_event(usage).props().is_some(), "{usage:?} is in the fixed list");
        }
    }

    #[test]
    fn a_turn_that_ends_is_counted_by_how_it_ended() {
        assert_eq!(event_for(Some(Status::Busy), Status::Ready), Some(Event::TurnFinished { outcome: "done" }));
        assert_eq!(event_for(Some(Status::Waiting), Status::Ready), Some(Event::TurnFinished { outcome: "done" }));
        assert_eq!(event_for(Some(Status::Busy), Status::Exited), Some(Event::TurnFinished { outcome: "exited" }));
    }

    #[test]
    fn a_session_that_closes_between_turns_is_not_a_turn() {
        assert_eq!(event_for(Some(Status::Ready), Status::Exited), None);
        assert_eq!(event_for(None, Status::Ready), None);
        assert_eq!(event_for(Some(Status::Busy), Status::Busy), None);
    }
}

const ENDPOINT: &str = "https://app.analite.dev/collect/batch";
const SITE: &str = "commonshell-desktop";
/// Most events in one request (the collector's limit).
const BATCH: usize = 50;
const EVERY: Duration = Duration::from_secs(5 * 60);

fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

/// The installed app's version: the one in tauri.conf.json, which a release bumps and the
/// updater compares. (`CARGO_PKG_VERSION` is the workspace's, always 0.1.0.)
static APP_VERSION: LazyLock<String> = LazyLock::new(|| {
    let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap_or_default();
    conf["version"].as_str().unwrap_or("unknown").to_string()
});

/// Which kind of device sent the count, in every event's props: `desktop-macos`,
/// `desktop-windows` or `desktop-linux`. The phone app sends `pwa-…` (`src/pwa/track.ts`).
fn device_type() -> &'static str {
    match platform() {
        "macos" => "desktop-macos",
        "windows" => "desktop-windows",
        _ => "desktop-linux",
    }
}

/// One outbox line as a collector hit, with the app version, platform, device type and
/// install ID added. None for a line that does not parse; those are dropped.
fn hit(line: &str, uid: &str) -> Option<Value> {
    let mut hit: Value = serde_json::from_str(line).ok()?;
    let mut props: Value = serde_json::from_str(hit.get("ep")?.as_str()?).ok()?;
    props["v"] = json!(*APP_VERSION);
    props["device_type"] = json!(device_type());
    hit["ep"] = json!(props.to_string());
    hit["pf"] = json!(platform());
    hit["uid"] = json!(uid);
    Some(hit)
}

async fn send(endpoint: &str, hits: Vec<Value>) -> bool {
    let body = json!({ "sid": SITE, "hits": hits });
    match reqwest::Client::new().post(endpoint).json(&body).timeout(Duration::from_secs(20)).send().await {
        Ok(res) => res.status().is_success(),
        Err(_) => false,
    }
}

/// Send what the app has recorded, to Analite. See `flush_in`.
pub async fn flush() {
    if let Ok(dir) = cs_core::config::data_dir() {
        flush_in(&dir, ENDPOINT).await;
    }
}

/// Send the outbox in `dir` to `endpoint`, a batch at a time. Each batch leaves the
/// outbox only once the collector has accepted it. Stops at the first refused batch,
/// which stays for next time. Returns false when something is left to send.
/// Makes no request, and no install ID, unless the person turned usage counts on.
pub async fn flush_in(dir: &Path, endpoint: &str) -> bool {
    if !telemetry::enabled_in(dir) {
        return true;
    }
    let Ok(uid) = telemetry::install_id_in(dir) else { return false };
    loop {
        // Turned off while a batch was on its way: send no more.
        if !telemetry::enabled_in(dir) {
            return true;
        }
        let Ok(lines) = telemetry::pending_in(dir) else { return false };
        if lines.is_empty() {
            return true;
        }
        let batch = &lines[..lines.len().min(BATCH)];
        let hits: Vec<Value> = batch.iter().filter_map(|line| hit(line, &uid)).collect();
        if !hits.is_empty() && !send(endpoint, hits).await {
            return false;
        }
        if telemetry::drop_sent_in(dir, batch.len()).is_err() {
            return false;
        }
    }
}

/// Count this launch, then send what is waiting now and every few minutes. Each step
/// does nothing while usage counts are off.
pub fn spawn() {
    // An ID or counts from a version that counted without asking.
    if !telemetry::enabled() {
        let _ = telemetry::set_enabled(false);
    }
    count_crashes();
    cs_session::on_usage(|usage| telemetry::record(session_event(usage)));
    telemetry::record(Event::AppOpened);
    tauri::async_runtime::spawn(async {
        loop {
            flush().await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Count a panic before the app stops (release builds abort on panic), then let the
/// usual hook report it. Only the fact is counted, never the message or where it was;
/// it is sent on the next launch.
fn count_crashes() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        telemetry::record(Event::AppCrashed);
        previous(info);
    }));
}

/// Whether the person turned usage counts on.
#[tauri::command]
pub fn telemetry_enabled() -> bool {
    telemetry::enabled()
}

/// Turn usage counts on or off (Settings → General → Privacy).
#[tauri::command]
pub fn telemetry_set(on: bool) -> Result<(), String> {
    telemetry::set_enabled(on).map_err(|e| e.to_string())
}

/// The UI reports which panel is open. Names outside the fixed list are ignored.
#[tauri::command]
pub fn telemetry_panel(panel: String) {
    if let Some(panel) = telemetry::panel(&panel) {
        telemetry::record(Event::PanelViewed { panel });
    }
}

#[cfg(test)]
mod send_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    /// A stand-in for the collector: answers every request with `status`, and keeps each request body.
    fn collector(status: u16) -> (String, Arc<Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/collect/batch", listener.local_addr().unwrap());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let seen = bodies.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                seen.lock().unwrap().push(read_body(&mut stream));
                let reply = format!("HTTP/1.1 {status} reply\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (url, bodies)
    }

    /// Reads one HTTP request and returns its JSON body.
    fn read_body(stream: &mut TcpStream) -> Value {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let head_end = loop {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "the request ended before its headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
        let length: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        while buf.len() < head_end + length {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "the request ended before its body");
            buf.extend_from_slice(&chunk[..n]);
        }
        serde_json::from_slice(&buf[head_end..head_end + length]).unwrap()
    }

    /// `dir` with usage counts turned on, and `events` waiting.
    fn outbox_with(dir: &Path, events: &[Event]) {
        telemetry::set_enabled_in(dir, true).unwrap();
        for event in events {
            telemetry::record_in(dir, *event).unwrap();
        }
    }

    #[test]
    fn each_waiting_event_is_sent_once_and_then_leaves_the_outbox() {
        let dir = tempfile::tempdir().unwrap();
        outbox_with(
            dir.path(),
            &[Event::AppOpened, Event::LearningRecorded { kind: "failed" }, Event::TurnFinished { outcome: "done" }],
        );
        let (url, bodies) = collector(202);

        assert!(tauri::async_runtime::block_on(flush_in(dir.path(), &url)));

        let sent = bodies.lock().unwrap();
        assert_eq!(sent.len(), 1, "one request for three events");
        let body = &sent[0];
        assert_eq!(body["sid"], "commonshell-desktop");
        let hits = body["hits"].as_array().unwrap();
        let names: Vec<&str> = hits.iter().map(|h| h["e"].as_str().unwrap()).collect();
        assert_eq!(names, ["app_opened", "learning_recorded", "turn_finished"]);
        for hit in hits {
            assert_eq!(hit["pf"], platform());
            let props: Value = serde_json::from_str(hit["ep"].as_str().unwrap()).unwrap();
            assert_eq!(props["v"], *APP_VERSION);
            assert_eq!(props["device_type"], device_type(), "every event says which device sent it");
            assert_eq!(hit["uid"], telemetry::install_id_in(dir.path()).unwrap(), "every hit carries the install ID");
        }
        assert!(telemetry::pending_in(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn a_refused_batch_stays_in_the_outbox_for_next_time() {
        let dir = tempfile::tempdir().unwrap();
        outbox_with(dir.path(), &[Event::AppOpened, Event::ResearchReused]);
        let (url, _bodies) = collector(500);

        assert!(!tauri::async_runtime::block_on(flush_in(dir.path(), &url)));
        assert_eq!(telemetry::pending_in(dir.path()).unwrap().len(), 2);
    }

    #[test]
    fn nothing_is_sent_and_no_id_is_made_while_usage_counts_are_off() {
        let dir = tempfile::tempdir().unwrap();
        // Counts left by a version that didn't ask.
        std::fs::create_dir_all(dir.path().join("telemetry")).unwrap();
        std::fs::write(dir.path().join("telemetry/outbox.jsonl"), "{\"e\":\"app_opened\",\"ep\":\"{}\"}\n").unwrap();
        let (url, bodies) = collector(202);

        assert!(tauri::async_runtime::block_on(flush_in(dir.path(), &url)));
        assert!(bodies.lock().unwrap().is_empty(), "no request");
        assert!(!dir.path().join("telemetry/install-id").exists(), "no ID");
    }

    #[test]
    fn the_device_type_names_the_desktop_os() {
        let expected = if cfg!(target_os = "macos") {
            "desktop-macos"
        } else if cfg!(target_os = "windows") {
            "desktop-windows"
        } else {
            "desktop-linux"
        };
        assert_eq!(device_type(), expected);
    }

    #[test]
    fn every_event_kind_carries_the_device_type_and_keeps_its_own_props() {
        let line = serde_json::to_string(&json!({ "e": "session_started", "ep": "{\"agent\":\"codex\",\"memory\":true}" })).unwrap();
        let sent = hit(&line, "0123456789abcdef0123456789abcdef").unwrap();
        let props: Value = serde_json::from_str(sent["ep"].as_str().unwrap()).unwrap();
        assert_eq!(props["device_type"], device_type());
        assert_eq!(props["agent"], "codex");
        assert_eq!(props["memory"], true);
        // Props that were empty get it too (app_opened, app_crashed…).
        let line = serde_json::to_string(&json!({ "e": "app_crashed", "ep": "{}" })).unwrap();
        let props: Value = serde_json::from_str(hit(&line, "x").unwrap()["ep"].as_str().unwrap()).unwrap();
        assert_eq!(props["device_type"], device_type());
    }

    #[test]
    fn events_say_the_released_version_not_the_crates() {
        let package: Value = serde_json::from_str(include_str!("../../package.json")).unwrap();
        assert_eq!(*APP_VERSION, package["version"], "a release bumps both files");
        assert_ne!(*APP_VERSION, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_real_endpoint_and_site_are_the_ones_the_collector_expects() {
        assert_eq!(ENDPOINT, "https://app.analite.dev/collect/batch");
        assert_eq!(SITE, "commonshell-desktop");
    }
}
