//! `cs test --target remote`: run a test in a tab of Chrome on any computer,
//! through the Commonshell Browser Link extension (apps/browser-extension,
//! protocol in its PROTOCOL.md).
//!
//! The extension pairs with the Commonshell app like a phone and keeps an
//! end-to-end encrypted peer-to-peer link to it (iroh: QUIC with TLS 1.3, both
//! ends authenticated by their device keys; relays only forward ciphertext).
//! Nothing listens on a network port. The app holds the link
//! (`cs_remote::RemoteBrowsers`); this runner reaches it over the app's
//! owner-only socket (`live.sock`) and sends two actions:
//!
//! - `test_start {run, nonce}`: the extension shows its Allow page; the answer
//!   is `{"type":"hello",...}` with the approved tab, or `{"type":"denied"}`.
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
    match reason {
        "tab_closed" => "tab closed (the test tab was closed)".into(),
        "canceled_by_user" => "canceled by user (Cancel on Chrome's debugging bar)".into(),
        "forbidden_url" => {
            "forbidden url (the tab went to a page the extension can't test; only http, https, file and about:blank)"
                .into()
        }
        "stopped_by_user" => "stopped by user (Stop in the Commonshell extension)".into(),
        "target_closed" => "target closed (Chrome detached the debugger; did the page crash?)".into(),
        "link_lost" => "link lost (the browser's connection to this Mac dropped)".into(),
        "not_running" | "closed" => "the run is no longer active in the browser".into(),
        other => format!("detached ({other})"),
    }
}

/// A live run in one approved tab. `cdp.rs` drives it through `call`.
pub struct ExtLink {
    pub hello: Hello,
    run: RemoteRun,
    ended: Mutex<Option<String>>,
    calls: AtomicU64,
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

    /// End the run: the extension detaches and keeps the tab.
    pub async fn close(&self) {
        if self.ended().is_none() {
            let _ = self.call("detach", json!({}), Duration::from_secs(5)).await;
        }
        self.set_ended("the run was closed".into());
    }
}

/// The prefix of the extension's error once the run has ended.
pub const DETACHED_PREFIX: &str = "detached: ";

/// Extra wait on the socket beyond what the app itself waits for the browser.
const SOCKET_SLACK: Duration = Duration::from_secs(15);

/// One approved run in a remote browser.
#[derive(Debug, Clone)]
struct RemoteRun {
    socket: PathBuf,
    /// The browser's device id (from `test_start`'s target), so every call goes
    /// to the one that approved, even if another attaches meanwhile.
    browser: String,
    nonce: String,
}

/// Ask the paired browser `browser` (id or name; the only one when `None`) to
/// run the test, and wait for the person there to click Allow.
pub async fn connect(run_name: &str, browser: Option<&str>, timeout: Duration) -> Result<Arc<ExtLink>> {
    let socket = super::live_socket_path()?;
    let nonce = new_nonce();
    let label = run_label(run_name);
    // Resolve the browser first, so a name maps to one device for the whole run.
    let list = request(&socket, &json!({"type": "remote_browser", "action": "list"}), Duration::from_secs(10)).await?;
    let browser = pick(&list["browsers"], browser)?;
    eprintln!(
        "Waiting for {}: the person there clicks Allow on the Commonshell page that opened (\"{label}\")…",
        browser.1
    );
    let start = json!({
        "type": "remote_browser",
        "browser": browser.0,
        "action": "test_start",
        "args": {"run": label, "nonce": nonce},
        "timeout_secs": timeout.as_secs(),
    });
    let frame = request(&socket, &start, timeout).await.map_err(|e| {
        if e.to_string().contains("didn't finish") {
            anyhow!("nobody clicked Allow in {} within {} s, so the test didn't run", browser.1, timeout.as_secs())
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
            bail!("the person at {} closed the Allow page without answering, so the test didn't run", browser.1)
        }
        Some("denied") => bail!("the person at {} denied the test run", browser.1),
        _ => bail!("the browser sent {:?} instead of hello", frame["type"]),
    }
    let hello = Hello {
        tab: frame["tab"].as_i64().unwrap_or_default(),
        url: frame["url"].as_str().unwrap_or_default().to_string(),
    };
    Ok(Arc::new(ExtLink {
        hello,
        run: RemoteRun { socket, browser: browser.0, nonce },
        ended: Mutex::new(None),
        calls: AtomicU64::new(1),
    }))
}

/// `(id, name)` of the browser to use.
fn pick(list: &Value, want: Option<&str>) -> Result<(String, String)> {
    let all: Vec<(String, String, bool)> = list
        .as_array()
        .map(|a| {
            a.iter()
                .map(|b| {
                    let tests = b["features"].as_array().is_some_and(|f| f.iter().any(|x| x == "tests"));
                    (
                        b["id"].as_str().unwrap_or_default().to_string(),
                        b["name"].as_str().unwrap_or_default().to_string(),
                        tests,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let want = want.map(str::trim).filter(|w| !w.is_empty());
    let found: Vec<&(String, String, bool)> = match want {
        None => all.iter().collect(),
        Some(w) => all.iter().filter(|(id, name, _)| id == w || name.eq_ignore_ascii_case(w)).collect(),
    };
    let (id, name, tests) = match (found.as_slice(), want) {
        ([one], _) => (*one).clone(),
        ([], None) => bail!(
            "no browser is connected to Commonshell. In the end user's Chrome, install the Commonshell Browser Link \
             extension, click its icon and pair it with the code from Commonshell → Settings → Phone"
        ),
        ([], Some(w)) => {
            let names: Vec<&str> = all.iter().map(|b| b.1.as_str()).collect();
            bail!("no connected browser is called {w:?} (connected: {})", if names.is_empty() { "none".into() } else { names.join(", ") })
        }
        (_, None) => {
            let names: Vec<&str> = all.iter().map(|b| b.1.as_str()).collect();
            bail!("{} browsers are connected ({}); pick one with --browser <name>", all.len(), names.join(", "))
        }
        (_, Some(w)) => bail!("several connected browsers are called {w:?}; use its id from `cs mcp` remote_browser list"),
    };
    if !tests {
        bail!("{name}'s Commonshell extension is too old to run tests; update it and pair again");
    }
    Ok((id, name))
}

impl RemoteRun {
    async fn call(&self, link: &ExtLink, action: &str, args: Value, limit: Duration) -> Result<Value> {
        let req = json!({
            "type": "remote_browser",
            "browser": self.browser,
            "action": "test_call",
            "args": {"nonce": self.nonce, "action": action, "args": args},
            "timeout_secs": limit.as_secs().max(1),
        });
        match request(&self.socket, &req, limit).await {
            Ok(v) => Ok(v),
            Err(e) => {
                let msg = format!("{e:#}");
                if let Some(reason) = msg.split(DETACHED_PREFIX).nth(1) {
                    let why = detached_reason(reason.trim());
                    link.set_ended(why.clone());
                    return Err(Detached(why).into());
                }
                if msg.contains("disconnected") || msg.contains("no connected browser") || msg.contains("no browser") {
                    let why = "the remote browser disconnected from Commonshell".to_string();
                    link.set_ended(why.clone());
                    return Err(Detached(why).into());
                }
                Err(e)
            }
        }
    }
}

/// One request on the app's socket; its `value`, or its `error`.
async fn request(socket: &std::path::Path, req: &Value, limit: Duration) -> Result<Value> {
    let (socket, req) = (socket.to_path_buf(), req.to_string());
    let reply = tokio::task::spawn_blocking(move || -> Result<Value> { blocking_request(&socket, &req, limit) })
        .await
        .context("the request to Commonshell stopped")??;
    if reply["ok"] != true {
        bail!("{}", reply["error"].as_str().unwrap_or("the browser refused"));
    }
    Ok(reply["value"].clone())
}

#[cfg(unix)]
fn blocking_request(socket: &std::path::Path, req: &str, limit: Duration) -> Result<Value> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(socket)
        .context("Commonshell isn't running on this Mac; remote browsers connect through the app")?;
    stream.set_read_timeout(Some(limit + SOCKET_SLACK))?;
    writeln!(stream, "{req}")?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).context("Commonshell didn't answer")?;
    serde_json::from_str(&line).context("Commonshell didn't answer (is it up to date?)")
}

#[cfg(not(unix))]
fn blocking_request(_: &std::path::Path, _: &str, _: Duration) -> Result<Value> {
    bail!("--target remote needs macOS or Linux")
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
    pub async fn start(run_name: &str, browser: Option<&str>, timeout: Duration) -> Result<Self> {
        let link = connect(run_name, browser, timeout).await?;
        let browser = link.run.browser.clone();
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
    fn picks_the_only_browser_or_the_named_one() {
        let one = (json!([{"id": "a", "name": "Ana's laptop", "features": ["tests"]}]));
        assert_eq!(pick(&one, None).unwrap(), ("a".into(), "Ana's laptop".into()));
        assert_eq!(pick(&one, Some("ana's LAPTOP")).unwrap().0, "a");
        assert!(pick(&one, Some("Bob")).unwrap_err().to_string().contains("connected: Ana's laptop"));
        let two = (json!([
            {"id": "a", "name": "A", "features": ["tests"]},
            {"id": "b", "name": "B", "features": ["tests"]}
        ]));
        assert!(pick(&two, None).unwrap_err().to_string().contains("--browser"));
        assert_eq!(pick(&two, Some("b")).unwrap().0, "b");
        assert!(pick(&json!([]), None).unwrap_err().to_string().contains("pair it"));
    }

    #[test]
    fn run_labels_are_short_and_clean() {
        assert_eq!(run_label("  a \n b "), "a b");
        assert_eq!(run_label(""), "Commonshell test");
        assert_eq!(run_label(&"x".repeat(300)).chars().count(), 200);
        assert_eq!(new_nonce().len(), 43);
    }

    #[test]
    fn refuses_an_extension_that_cannot_run_tests() {
        let old = (json!([{"id": "a", "name": "Old", "agent": "Chrome"}]));
        assert!(pick(&old, None).unwrap_err().to_string().contains("too old"));
    }

    #[tokio::test]
    async fn the_app_being_closed_is_a_clear_error() {
        let dir = std::env::temp_dir().join(format!("cs-remote-{}", std::process::id()));
        let err = request(&dir.join("none.sock"), &json!({}), Duration::from_secs(1)).await.unwrap_err();
        assert!(err.to_string().contains("isn't running"), "{err}");
    }
}
