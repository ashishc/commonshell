//! `cs test --target remote`: run a test in a tab of Chrome on any computer,
//! through the Commonshell Browser Link extension (apps/browser-extension,
//! protocol in its PROTOCOL.md).
//!
//! The extension shows a connection code (`csb1.…`). With it this runner dials
//! the browser directly over an end-to-end encrypted peer-to-peer link
//! (`cs_web`: iroh, QUIC with TLS 1.3; relays only forward ciphertext) and
//! sends two requests:
//!
//! - `test_start {run, nonce, from}`: the extension shows its Allow page; the
//!   answer is `{"type":"hello",...}` with the approved tab, or `{"type":"denied"}`.
//! - `test_call {nonce, action, args}`: one call (`cdp`, `navigate`,
//!   `screenshot`, `info`, `detach`) in that tab. Once the run is over the
//!   extension answers `detached: <reason>`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::config::TestConfig;

pub const PROTOCOL_VERSION: u64 = 1;

/// How long to wait for the person to click Allow, unless configured.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(120);

/// How long to wait for Allow: `COMMONSHELL_REMOTE_TIMEOUT_SECS`, else
/// `test.remote_timeout_secs`, else 120 s.
pub fn allow_timeout(cfg: &TestConfig) -> Duration {
    let secs = std::env::var("COMMONSHELL_REMOTE_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or(cfg.remote_timeout_secs)
        .unwrap_or(DEFAULT_CONNECT_TIMEOUT.as_secs());
    Duration::from_secs(secs.max(1))
}

/// 32 random bytes as URL-safe base64 (43 characters of `A-Z a-z 0-9 - _`).
pub fn new_nonce() -> String {
    use base64::Engine;
    use rand::RngExt;
    let b: [u8; 32] = rand::rng().random();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// The run name shown on the Allow page: 1 to 200 characters.
pub fn run_label(name: &str) -> String {
    let n: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = if n.is_empty() { "Commonshell test".to_string() } else { n };
    if n.chars().count() <= 200 { n } else { n.chars().take(199).collect::<String>() + "…" }
}

/// The tab the person approved.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub tab: i64,
    pub url: String,
}

/// The run ended on the browser's side (tab closed, Stop, link lost, ...).
#[derive(Debug, Clone)]
pub struct Detached(pub String);

impl std::fmt::Display for Detached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Chrome ended the test run: {}. Commonshell doesn't reconnect on its own; run the test again to start a new run", self.0)
    }
}

impl std::error::Error for Detached {}

/// What a `detached` reason means.
pub fn detached_reason(reason: &str) -> String {
    // The extension may add what it saw: "target_closed; tab at … ".
    if let Some((base, detail)) = reason.split_once("; ") {
        return format!("{} [{detail}]", detached_reason(base));
    }
    match reason {
        "tab_closed" => "tab closed (the test tab was closed)".into(),
        "canceled_by_user" => "canceled by user (Cancel on Chrome's debugging bar)".into(),
        "forbidden_url" => {
            "forbidden url (the tab went to a page the extension can't test; only http, https, file and about:blank)"
                .into()
        }
        "stopped_by_user" => "stopped by user (Stop in the Commonshell extension)".into(),
        "target_closed" => "target closed (Chrome detached the debugger; did the page crash?)".into(),
        "link_lost" => "link lost (the browser's connection to this computer dropped)".into(),
        "not_running" | "closed" => "the run is no longer active in the browser".into(),
        other => format!("detached ({other})"),
    }
}

/// A live run in one approved tab. `cdp.rs` drives it through `call`.
pub struct ExtLink {
    pub hello: Hello,
    /// The browser's name, as it says in its hello.
    pub name: String,
    run: RemoteRun,
    ended: Mutex<Option<String>>,
    calls: AtomicU64,
    progress: Mutex<Option<(tokio::sync::mpsc::UnboundedSender<Value>, tokio::task::JoinHandle<()>)>>,
    /// The relay on this computer, when this run started it ("This computer").
    _relay: Option<iroh_relay::server::Server>,
}

impl std::fmt::Debug for ExtLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtLink").field("hello", &self.hello).field("ended", &self.ended()).finish()
    }
}

impl ExtLink {
    /// Why the run is over, if it is.
    pub fn ended(&self) -> Option<String> {
        self.ended.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_ended(&self, why: String) {
        let mut ended = self.ended.lock().unwrap_or_else(|e| e.into_inner());
        if ended.is_none() {
            *ended = Some(why);
        }
    }

    /// One call (`cdp`, `navigate`, `screenshot`, `info`, `detach`) in the tab.
    pub async fn call(&self, action: &str, args: Value, limit: Duration) -> Result<Value> {
        if let Some(why) = self.ended() {
            return Err(Detached(why).into());
        }
        let n = self.calls.fetch_add(1, Ordering::Relaxed);
        let started = std::time::Instant::now();
        let answer = self.run.call(self, action, args.clone(), limit).await;
        if std::env::var_os("COMMONSHELL_REMOTE_DEBUG").is_some() {
            let what = args["method"].as_str().unwrap_or(action);
            eprintln!("[remote] {n} {what} {} ms {}", started.elapsed().as_millis(), if answer.is_ok() { "ok" } else { "failed" });
        }
        answer
    }

    /// Show the test's progress in the extension's popup (the `.side` being
    /// run, then each step: running, ok or fail). Sent in order, in the
    /// background; never holds up the test.
    pub fn progress(self: &Arc<Self>, event: Value) {
        let mut tx = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        if tx.is_none() {
            let (send, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
            let weak = Arc::downgrade(self);
            let task = tokio::spawn(async move {
                while let Some(event) = rx.recv().await {
                    let Some(link) = weak.upgrade() else { break };
                    if link.ended().is_some() {
                        break;
                    }
                    let _ = link.call("progress", event, Duration::from_secs(5)).await;
                }
            });
            *tx = Some((send, task));
        }
        let _ = tx.as_ref().map(|(t, _)| t.send(event));
    }

    /// End the run: the extension detaches and keeps the tab.
    pub async fn close(&self) {
        // Let the popup show the last steps before the run ends.
        let progress = self.progress.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((send, task)) = progress {
            drop(send);
            let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        }
        if self.ended().is_none() {
            let _ = self.call("detach", json!({}), Duration::from_secs(5)).await;
        }
        self.set_ended("the run was closed".into());
    }
}

/// The prefix of the extension's error once the run has ended.
pub const DETACHED_PREFIX: &str = "detached: ";

/// How long to wait to reach the browser.
const DIAL_TIMEOUT: Duration = Duration::from_secs(30);

/// One approved run in a remote browser.
struct RemoteRun {
    session: cs_web::Session,
    /// Keeps the link's endpoint open for the run.
    _device: cs_web::Device,
    nonce: String,
}

/// The browser's connection code: `code`, else `COMMONSHELL_BROWSER_CODE`.
pub fn browser_code(code: Option<&str>) -> Result<String> {
    let code = code
        .map(str::to_string)
        .or_else(|| std::env::var("COMMONSHELL_BROWSER_CODE").ok())
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .context(
            "which browser? In that Chrome, install the Commonshell Browser Link extension, click its icon, copy \
             the connection code, and pass it with --browser <code> (or set COMMONSHELL_BROWSER_CODE)",
        )?;
    cs_web::LinkCode::decode(&code)?;
    Ok(code)
}

/// Dial the browser showing `code` and ask the person there to allow the run.
pub async fn connect(run_name: &str, code: Option<&str>, timeout: Duration) -> Result<Arc<ExtLink>> {
    let code = browser_code(code)?;
    let relay = cs_web::Relay::of_code(&code);
    // "This computer": the browser waits on a relay here; start it if none runs.
    let local = match &relay {
        cs_web::Relay::Own(url) => super::local_relay::addr(url),
        _ => None,
    };
    let local_relay = match local {
        Some(addr) => super::local_relay::ensure(addr).await?,
        None => None,
    };
    let device = cs_web::Device::start_on(None, relay).await?;
    let (session, name) = device.dial(&code, "Commonshell", DIAL_TIMEOUT).await.map_err(|e| {
        let msg = format!("{e:#}");
        if msg.contains("timed out") && local.is_some() {
            anyhow!("couldn't reach the browser in {} s: is that Chrome open, with Browser Link on \"This computer\"?", DIAL_TIMEOUT.as_secs())
        } else if msg.contains("timed out") {
            anyhow!("couldn't reach the browser in {} s: is that Chrome open and online?", DIAL_TIMEOUT.as_secs())
        } else {
            e
        }
    })?;
    let nonce = new_nonce();
    let label = run_label(run_name);
    eprintln!("Waiting for {name}: the person there clicks Allow on the Commonshell page that opened (\"{label}\")…");
    let frame = session
        .call("test_start", json!({"run": label, "nonce": nonce, "from": "Commonshell"}), Some(timeout))
        .await
        .map_err(|e| {
            if e.to_string().contains("did not answer in time") {
                anyhow!("nobody clicked Allow in {name} within {} s, so the test didn't run", timeout.as_secs())
            } else {
                e
            }
        })?;
    if frame["nonce"].as_str() != Some(nonce.as_str()) || frame["version"].as_u64() != Some(PROTOCOL_VERSION) {
        bail!("the browser answered with the wrong run (nonce or version); is its extension up to date?");
    }
    match frame["type"].as_str() {
        Some("hello") => {}
        Some("denied") if frame["why"] == "page_closed" => {
            bail!("the person at {name} closed the Allow page without answering, so the test didn't run")
        }
        Some("denied") => bail!("the person at {name} denied the test run"),
        _ => bail!("the browser sent {:?} instead of hello", frame["type"]),
    }
    let hello = Hello {
        tab: frame["tab"].as_i64().unwrap_or_default(),
        url: frame["url"].as_str().unwrap_or_default().to_string(),
    };
    Ok(Arc::new(ExtLink {
        hello,
        name,
        run: RemoteRun { session, _device: device, nonce },
        ended: Mutex::new(None),
        calls: AtomicU64::new(1),
        progress: Mutex::new(None),
        _relay: local_relay,
    }))
}

impl RemoteRun {
    async fn call(&self, link: &ExtLink, action: &str, args: Value, limit: Duration) -> Result<Value> {
        let args = json!({"nonce": self.nonce, "action": action, "args": args});
        match self.session.call("test_call", args, Some(limit)).await {
            Ok(v) => Ok(v),
            Err(e) => {
                let msg = format!("{e:#}");
                if let Some(reason) = msg.split(DETACHED_PREFIX).nth(1) {
                    let why = detached_reason(reason.trim());
                    link.set_ended(why.clone());
                    return Err(Detached(why).into());
                }
                if self.session.is_closed() {
                    let why = "the link to the browser dropped".to_string();
                    link.set_ended(why.clone());
                    return Err(Detached(why).into());
                }
                Err(e)
            }
        }
    }
}

// ------------------------------------------------- held runs (cs mcp remote_browser)

/// A run the MCP `remote_browser` tool keeps open between calls, for
/// screenshots and recordings of the approved tab.
pub struct Live {
    pub link: Arc<ExtLink>,
    pub browser: String,
    recording: Option<Recording>,
}

struct Recording {
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<(PathBuf, usize)>>,
    started: std::time::Instant,
}

/// A finished recording.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub path: PathBuf,
    pub frames: usize,
    pub secs: f64,
}

const SHOT_LIMIT: Duration = Duration::from_secs(30);

impl Live {
    /// Ask the browser for a run (the person there clicks Allow).
    pub async fn start(run_name: &str, code: Option<&str>, timeout: Duration) -> Result<Self> {
        let link = connect(run_name, code, timeout).await?;
        let browser = link.name.clone();
        Ok(Self { link, browser, recording: None })
    }

    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    /// A PNG of the tab: saved under captures, and its base64.
    pub async fn screenshot(&self) -> Result<(PathBuf, String)> {
        use base64::Engine;
        let shot = self.link.call("screenshot", json!({}), SHOT_LIMIT).await?;
        let data = shot["data"].as_str().context("the browser sent no picture")?.to_string();
        let png = base64::engine::general_purpose::STANDARD.decode(&data).context("the browser sent a broken picture")?;
        let path = super::browse::captures_dir()?.join(format!("Screenshot {}.png", super::browse::stamp()));
        std::fs::write(&path, png)?;
        Ok((path, data))
    }

    /// Start recording the tab at about `fps` frames a second (1 to 10; the
    /// link's speed may give fewer). Frames are JPEG screenshots taken from here.
    pub fn record_start(&mut self, fps: u32) -> Result<()> {
        use base64::Engine;
        if self.recording.is_some() {
            bail!("already recording; stop it first");
        }
        let mov = super::browse::captures_dir()?.join(format!("Recording {}.mov", super::browse::stamp()));
        let link = self.link.clone();
        let every = Duration::from_millis(1000 / u64::from(fps.clamp(1, 10)));
        let (stop, mut stopped) = tokio::sync::oneshot::channel();
        let started = std::time::Instant::now();
        let task = tokio::spawn(async move {
            let mut writer: Option<super::movie::MovieWriter> = None;
            let mut size = (0, 0);
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    _ = tick.tick() => {}
                }
                if started.elapsed() > super::browse::MAX_RECORDING || link.ended().is_some() {
                    break;
                }
                let at = started.elapsed().as_millis() as u32;
                // A missed frame (the page navigating) just shows the last one longer.
                let Ok(shot) = link
                    .call("cdp", json!({"method": "Page.captureScreenshot", "params": {"format": "jpeg", "quality": 70}}), SHOT_LIMIT)
                    .await
                else {
                    continue;
                };
                let Ok(jpeg) = base64::engine::general_purpose::STANDARD.decode(shot["data"].as_str().unwrap_or_default())
                else {
                    continue;
                };
                let this = super::browse::jpeg_size(&jpeg).unwrap_or((1280, 800));
                if writer.is_none() {
                    writer = Some(super::movie::MovieWriter::create(&mov, this.0, this.1)?);
                    size = this;
                }
                // Every frame must be the same size; one that isn't (the
                // window was resized) is skipped.
                if this != size {
                    continue;
                }
                if let Some(w) = writer.as_mut()
                    && w.frame(&jpeg, at).is_err()
                {
                    break;
                }
            }
            let writer = writer.context("nothing was recorded (the tab sent no frames)")?;
            let frames = writer.frames();
            let mov = writer.finish(started.elapsed().as_millis() as u32)?;
            Ok((tokio::task::spawn_blocking(move || super::browse::to_mp4(&mov)).await?, frames))
        });
        self.recording = Some(Recording { stop, task, started });
        Ok(())
    }

    /// Stop recording and write the movie (MP4 on macOS, else QuickTime).
    pub async fn record_stop(&mut self) -> Result<Recorded> {
        let r = self.recording.take().context("not recording; use record_start first")?;
        let secs = r.started.elapsed().as_secs_f64();
        let _ = r.stop.send(());
        let (path, frames) = r.task.await.context("the recording stopped")??;
        Ok(Recorded { path, frames, secs })
    }

    /// End the run (finishing a recording first); the browser keeps the tab.
    pub async fn stop(mut self) -> Option<Result<Recorded>> {
        let rec = if self.recording.is_some() { Some(self.record_stop().await) } else { None };
        self.link.close().await;
        rec
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_labels_are_short_and_clean() {
        assert_eq!(run_label("  a \n b "), "a b");
        assert_eq!(run_label(""), "Commonshell test");
        assert_eq!(run_label(&"x".repeat(300)).chars().count(), 200);
        assert_eq!(new_nonce().len(), 43);
    }

    #[test]
    fn needs_a_valid_code() {
        assert!(browser_code(Some("  ")).is_err() || std::env::var_os("COMMONSHELL_BROWSER_CODE").is_some());
        assert!(browser_code(Some("cs1.abc")).unwrap_err().to_string().contains("csb1."));
    }
}
