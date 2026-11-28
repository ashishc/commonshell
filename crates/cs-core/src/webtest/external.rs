//! `cs test --target external`: run a test in the person's own Chrome through
//! the Commonshell Browser Link extension (apps/browser-extension, protocol in
//! its PROTOCOL.md).
//!
//! The runner is the server. For each run it listens on `127.0.0.1:0` at a
//! fresh `/ext/<uuid>` path with a fresh nonce, opens the extension's
//! connect.html in Chrome, and waits for the extension to connect after the
//! person clicks Allow. It accepts exactly one WebSocket (the right path,
//! `Origin: chrome-extension://<id>`, `Host: 127.0.0.1:<port>`), then closes
//! the listener; the first frame must be `hello` (or `denied`) with version 1
//! and the nonce. Calls then go out as `call` frames (see `cdp.rs`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::Message;

use crate::config::TestConfig;

/// The extension's ID, fixed by the public `key` in its manifest.json.
pub const EXTENSION_ID: &str = "fgififcapjiaemdealhicdjabofplffh";

/// Extension IDs whose `Origin` is accepted (a Web Store copy would add its ID here).
pub const ALLOWED_EXTENSION_IDS: &[&str] = &[EXTENSION_ID];

pub const PROTOCOL_VERSION: u64 = 1;

/// How long to wait for the person to click Allow, unless configured.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(120);

/// How to install the extension, for error messages.
pub const INSTALL_HELP: &str = "Is the Commonshell Browser Link extension installed and enabled in Chrome? To install it: \
open chrome://extensions, turn on Developer mode, click \"Load unpacked\" and pick the apps/browser-extension folder \
of the Commonshell repo (if it is installed, check that it is turned on). Then run the test again and click Allow \
on the page that opens in Chrome.";

/// Opens the connect URL in Chrome. Injectable so tests drive a test Chrome.
pub type Opener = Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;

#[derive(Clone)]
pub struct ExternalOptions {
    /// How long to wait for `hello` or `denied`.
    pub timeout: Duration,
    pub opener: Opener,
}

impl ExternalOptions {
    /// From config and environment:
    /// `COMMONSHELL_EXTERNAL_TIMEOUT_SECS` (else `test.external_timeout_secs`, else 120)
    /// and `COMMONSHELL_EXTERNAL_OPENER`, a program run with the URL as its one
    /// argument (else `test.external_opener`, else Chrome itself).
    pub fn from_config(cfg: &TestConfig) -> Self {
        let secs = std::env::var("COMMONSHELL_EXTERNAL_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .or(cfg.external_timeout_secs)
            .unwrap_or(DEFAULT_CONNECT_TIMEOUT.as_secs());
        let program = std::env::var("COMMONSHELL_EXTERNAL_OPENER")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|p| vec![p])
            .or_else(|| cfg.external_opener.clone().filter(|v| !v.is_empty()));
        let opener: Opener = match program {
            Some(argv) => Arc::new(move |url: &str| run_opener(&argv, url)),
            None => Arc::new(open_in_chrome),
        };
        Self { timeout: Duration::from_secs(secs.max(1)), opener }
    }
}

fn run_opener(argv: &[String], url: &str) -> Result<()> {
    let status = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .arg(url)
        .status()
        .with_context(|| format!("running the opener {:?}", argv[0]))?;
    if !status.success() {
        bail!("the opener {:?} failed ({status})", argv[0]);
    }
    Ok(())
}

/// Open `url` in the person's Google Chrome.
pub fn open_in_chrome(url: &str) -> Result<()> {
    if cfg!(target_os = "macos") {
        let status = std::process::Command::new("open")
            .args(["-a", "Google Chrome", url])
            .status()
            .context("running `open -a \"Google Chrome\"`")?;
        if !status.success() {
            bail!("couldn't open Google Chrome (`open -a \"Google Chrome\"` failed: {status}). Is Chrome installed?");
        }
        return Ok(());
    }
    if cfg!(target_os = "linux") {
        for bin in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"] {
            match std::process::Command::new(bin)
                .arg(url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                Ok(_) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("starting {bin}")),
            }
        }
        bail!("no Chrome found (tried google-chrome, google-chrome-stable, chromium, chromium-browser)");
    }
    #[cfg(windows)]
    {
        let chrome = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|root| std::path::Path::new(&root).join(r"Google\Chrome\Application\chrome.exe"))
            .find(|p| p.is_file())
            .context("Google Chrome isn't installed (no chrome.exe under Program Files or AppData)")?;
        std::process::Command::new(&chrome)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("starting {}", chrome.display()))?;
        return Ok(());
    }
    #[cfg(not(windows))]
    bail!(
        "--target external can't open Chrome on this system; set COMMONSHELL_EXTERNAL_OPENER to a program that opens a URL in Chrome"
    )
}

/// 32 random bytes as URL-safe base64 (43 characters of `A-Z a-z 0-9 - _`).
pub fn new_nonce() -> String {
    use base64::Engine;
    use rand::RngExt;
    let b: [u8; 32] = rand::rng().random();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Percent-encode everything but RFC 3986 unreserved characters.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The run name shown on connect.html: 1 to 200 characters.
pub fn run_label(name: &str) -> String {
    let n: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = if n.is_empty() { "Commonshell test".to_string() } else { n };
    if n.chars().count() <= 200 { n } else { n.chars().take(199).collect::<String>() + "…" }
}

pub fn connect_url(ext_id: &str, relay: &str, run: &str, nonce: &str) -> String {
    format!(
        "chrome-extension://{ext_id}/connect.html?relay={}&run={}&nonce={}",
        url_encode(relay),
        url_encode(run),
        url_encode(nonce)
    )
}

/// Why the handshake was refused (checked before the upgrade is accepted).
fn check_upgrade(req: &Request, path: &str, port: u16) -> std::result::Result<(), (StatusCode, String)> {
    if req.uri().path() != path || req.uri().query().is_some() {
        return Err((StatusCode::NOT_FOUND, format!("wrong path {}", req.uri())));
    }
    let header = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    let origin = header("origin").unwrap_or_default();
    let allowed = ALLOWED_EXTENSION_IDS.iter().any(|id| origin == format!("chrome-extension://{id}"));
    if !allowed {
        return Err((StatusCode::FORBIDDEN, format!("Origin {origin:?} is not the Commonshell extension")));
    }
    let host = header("host").unwrap_or_default();
    if host != format!("127.0.0.1:{port}") {
        return Err((StatusCode::FORBIDDEN, format!("Host {host:?} is not 127.0.0.1:{port}")));
    }
    Ok(())
}

/// What the extension said first.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub tab: i64,
    pub url: String,
}

/// Wait for one valid WebSocket on `listener` and its `hello`. Upgrades that
/// fail the checks are refused (403/404) and the wait goes on; the first
/// accepted one is the only one, and the listener is dropped right after.
async fn accept_one(
    listener: TcpListener,
    path: &str,
    nonce: &str,
    deadline: Instant,
    timeout: Duration,
) -> Result<(Hello, tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>)> {
    let port = listener.local_addr()?.port();
    let expired = || {
        anyhow!("Chrome didn't connect within {} s, so the test didn't run. {INSTALL_HELP}", timeout.as_secs())
    };
    let ws = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let (tcp, peer) = match tokio::time::timeout(left, listener.accept()).await {
            Err(_) => return Err(expired()),
            Ok(r) => r.context("accepting a connection")?,
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let path = path.to_string();
        let refused = Arc::new(Mutex::new(None::<String>));
        let refused2 = refused.clone();
        let callback = move |req: &Request, resp: Response| -> std::result::Result<Response, ErrorResponse> {
            match check_upgrade(req, &path, port) {
                Ok(()) => Ok(resp),
                Err((status, why)) => {
                    *refused2.lock().unwrap_or_else(|e| e.into_inner()) = Some(why.clone());
                    let mut r = ErrorResponse::new(Some(why));
                    *r.status_mut() = status;
                    Err(r)
                }
            }
        };
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left.min(Duration::from_secs(10)), tokio_tungstenite::accept_hdr_async(tcp, callback))
            .await
        {
            Ok(Ok(ws)) => break ws,
            // Refused or not a WebSocket: keep waiting for the extension.
            Ok(Err(_)) | Err(_) => {
                if let Some(why) = refused.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    eprintln!("refused a connection to the test relay: {why}");
                }
                if Instant::now() >= deadline {
                    return Err(expired());
                }
            }
        }
    };
    // Exactly one connection per run.
    drop(listener);
    let mut ws = ws;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let msg = match tokio::time::timeout(left, ws.next()).await {
            Err(_) => {
                let _ = ws.close(None).await;
                return Err(expired());
            }
            Ok(None) | Ok(Some(Err(_))) => bail!("the extension closed the connection before saying hello"),
            Ok(Some(Ok(m))) => m,
        };
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) => bail!("the extension closed the connection before saying hello"),
            _ => {
                let _ = ws.close(None).await;
                bail!("the extension's first frame wasn't text");
            }
        };
        let frame: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let kind = frame["type"].as_str().unwrap_or_default();
        if kind == "ping" {
            continue;
        }
        let refusal = if kind != "hello" && kind != "denied" {
            Some(format!("its first frame was {kind:?}, not hello"))
        } else if frame["version"].as_u64() != Some(PROTOCOL_VERSION) {
            Some(format!(
                "it speaks protocol version {}, this runner speaks {PROTOCOL_VERSION}; update Commonshell or the extension",
                frame["version"]
            ))
        } else if frame["nonce"].as_str() != Some(nonce) {
            Some("wrong nonce".into())
        } else if kind == "hello" && frame["tab"].as_i64().is_none() {
            Some("hello has no tab".into())
        } else {
            None
        };
        if let Some(why) = refusal {
            let _ = ws.close(None).await;
            bail!("refused the extension's connection: {why}");
        }
        if kind == "denied" {
            let _ = ws.close(None).await;
            bail!("you denied the test run in Chrome");
        }
        let tab = frame["tab"].as_i64().unwrap_or_default();
        let url = frame["url"].as_str().unwrap_or_default().to_string();
        return Ok((Hello { tab, url }, ws));
    }
}

/// Start a run: listen, open connect.html, wait for Allow. `tab`, if given,
/// is the tab the person must pick: its id, or the start of its URL.
pub async fn connect(run_name: &str, tab: Option<&str>, opts: &ExternalOptions) -> Result<Arc<ExtLink>> {
    // Loopback only, never 0.0.0.0.
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.context("listening on 127.0.0.1")?;
    let port = listener.local_addr()?.port();
    let path = format!("/ext/{}", super::side::uuid());
    let nonce = new_nonce();
    let relay = format!("ws://127.0.0.1:{port}{path}");
    let mut label = run_label(run_name);
    if let Some(t) = tab {
        label = run_label(&format!("{label} (pick the tab {t})"));
    }
    let url = connect_url(EXTENSION_ID, &relay, &label, &nonce);
    let deadline = Instant::now() + opts.timeout;
    (opts.opener)(&url).context("opening the Commonshell connect page in Chrome")?;
    eprintln!("Waiting for Chrome: click Allow on the Commonshell page that opened there (\"{label}\")…");
    let (hello, ws) = accept_one(listener, &path, &nonce, deadline, opts.timeout).await?;
    let link = ExtLink::start(hello, ws);
    if let Some(want) = tab {
        let h = &link.hello;
        let matches = want.trim().parse::<i64>().map(|id| id == h.tab).unwrap_or(false) || h.url.starts_with(want.trim());
        if !matches {
            link.close().await;
            bail!("you allowed tab {} ({}), but --tab asked for {want:?}; run again and pick that tab", h.tab, h.url);
        }
    }
    Ok(link)
}

/// The run ended on Chrome's side (a `detached` frame or a closed socket).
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
        other => format!("detached ({other})"),
    }
}

type Pending = HashMap<u64, oneshot::Sender<std::result::Result<Value, String>>>;

/// A live connection to the extension: one approved tab.
pub struct ExtLink {
    pub hello: Hello,
    out: mpsc::UnboundedSender<Message>,
    pending: Arc<Mutex<Pending>>,
    ended: Arc<Mutex<Option<String>>>,
    next_id: AtomicU64,
}

impl std::fmt::Debug for ExtLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtLink").field("hello", &self.hello).field("ended", &self.ended()).finish()
    }
}

impl ExtLink {
    fn start(hello: Hello, ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Arc<Self> {
        let (mut sink, mut stream) = ws.split();
        let (out, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Arc<Mutex<Pending>> = Arc::default();
        let ended: Arc<Mutex<Option<String>>> = Arc::default();
        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let close = matches!(m, Message::Close(_));
                if sink.send(m).await.is_err() || close {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let (p, e) = (pending.clone(), ended.clone());
        tokio::spawn(async move {
            let end = |why: String| {
                let mut ended = e.lock().unwrap_or_else(|x| x.into_inner());
                if ended.is_none() {
                    *ended = Some(why);
                }
                drop(ended);
                // Every call still waiting fails with the reason.
                p.lock().unwrap_or_else(|x| x.into_inner()).clear();
            };
            loop {
                let text = match stream.next().await {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                        end("the extension closed the connection".into());
                        break;
                    }
                    Some(Ok(_)) => continue,
                };
                let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
                match frame["type"].as_str() {
                    Some("result") => {
                        let Some(id) = frame["id"].as_u64() else { continue };
                        let tx = p.lock().unwrap_or_else(|x| x.into_inner()).remove(&id);
                        if let Some(tx) = tx {
                            let r = if frame["ok"] == true {
                                Ok(frame["value"].clone())
                            } else {
                                Err(frame["error"].as_str().unwrap_or("the extension refused the call").to_string())
                            };
                            let _ = tx.send(r);
                        }
                    }
                    Some("detached") => {
                        end(detached_reason(frame["reason"].as_str().unwrap_or("unknown")));
                        break;
                    }
                    // ping, cdp_event and frame types added later.
                    _ => {}
                }
            }
        });
        Arc::new(Self { hello, out, pending, ended, next_id: AtomicU64::new(1) })
    }

    /// Why the run is over, if it is.
    pub fn ended(&self) -> Option<String> {
        self.ended.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Send a `call` and wait for its `result`.
    pub async fn call(&self, action: &str, args: Value, limit: Duration) -> Result<Value> {
        if let Some(why) = self.ended() {
            return Err(Detached(why).into());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        let frame = json!({"type": "call", "id": id, "action": action, "args": args});
        if self.out.send(Message::text(frame.to_string())).is_err() {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            return Err(Detached(self.ended().unwrap_or_else(|| "the connection is closed".into())).into());
        }
        // The run may have ended between the check above and the insert.
        if let Some(why) = self.ended() {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            return Err(Detached(why).into());
        }
        let started = Instant::now();
        let answer = tokio::time::timeout(limit, rx).await;
        if std::env::var_os("COMMONSHELL_EXTERNAL_DEBUG").is_some() {
            let what = args["method"].as_str().unwrap_or(action);
            let ok = matches!(answer, Ok(Ok(Ok(_))));
            eprintln!("[external] {id} {what} {} ms {}", started.elapsed().as_millis(), if ok { "ok" } else { "failed" });
        }
        match answer {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(msg))) => Err(anyhow!("{msg}")),
            Ok(Err(_)) => Err(Detached(self.ended().unwrap_or_else(|| "the connection is closed".into())).into()),
            Err(_) => {
                self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                bail!("the extension didn't answer {action} within {} s", limit.as_secs())
            }
        }
    }

    /// End the run: ask the extension to detach (it keeps the tab), then close.
    pub async fn close(&self) {
        if self.ended().is_none() {
            let _ = self.call("detach", json!({}), Duration::from_secs(5)).await;
        }
        let mut ended = self.ended.lock().unwrap_or_else(|e| e.into_inner());
        if ended.is_none() {
            *ended = Some("the run was closed".into());
        }
        drop(ended);
        let _ = self.out.send(Message::Close(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    /// What the fake extension does once connected.
    #[derive(Clone, Copy, PartialEq)]
    enum Act {
        Hello,
        Deny,
        WrongNonce,
        WrongVersion,
        HelloThenDetachOnCall,
    }

    fn parse_url(url: &str) -> (String, String) {
        let q = url.split_once('?').unwrap().1;
        let get = |k: &str| {
            let raw = q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).unwrap().to_string();
            // Undo url_encode.
            let mut out = Vec::new();
            let b = raw.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'%' {
                    out.push(u8::from_str_radix(&raw[i + 1..i + 3], 16).unwrap());
                    i += 3;
                } else {
                    out.push(b[i]);
                    i += 1;
                }
            }
            String::from_utf8(out).unwrap()
        };
        (get("relay"), get("nonce"))
    }

    /// An opener that plays the extension: connects with `origin` (and an
    /// optional wrong path or Host) and does `act`.
    fn fake_extension(origin: &'static str, act: Act, bad_first: Option<(&'static str, &'static str)>) -> Opener {
        Arc::new(move |url: &str| {
            assert!(url.starts_with(&format!("chrome-extension://{EXTENSION_ID}/connect.html?relay=ws%3A%2F%2F127.0.0.1%3A")));
            let (relay, nonce) = parse_url(url);
            tokio::spawn(async move {
                if let Some((what, val)) = bad_first {
                    // A bad upgrade first: it must be refused and the run must go on.
                    let target = if what == "path" { relay.rsplit_once('/').unwrap().0.to_string() + "/" + val } else { relay.clone() };
                    let mut req = target.into_client_request().unwrap();
                    req.headers_mut().insert("origin", if what == "origin" { val } else { origin }.parse().unwrap());
                    if what == "host" {
                        req.headers_mut().insert("host", val.parse().unwrap());
                    }
                    let err = tokio_tungstenite::connect_async(req).await.unwrap_err().to_string();
                    assert!(err.contains("403") || err.contains("404"), "{err}");
                }
                let mut req = relay.into_client_request().unwrap();
                req.headers_mut().insert("origin", origin.parse().unwrap());
                let Ok((mut ws, _)) = tokio_tungstenite::connect_async(req).await else { return };
                let send = |v: Value| Message::text(v.to_string());
                let _ = ws.send(send(json!({"type": "ping"}))).await;
                let frame = match act {
                    Act::Deny => json!({"type": "denied", "version": 1, "nonce": nonce}),
                    Act::WrongNonce => json!({"type": "hello", "version": 1, "nonce": "AAAAAAAAAAAAAAAAAAAA", "tab": 1, "url": "about:blank"}),
                    Act::WrongVersion => json!({"type": "hello", "version": 2, "nonce": nonce, "tab": 1, "url": "about:blank"}),
                    _ => json!({"type": "hello", "version": 1, "nonce": nonce, "tab": 7, "url": "http://127.0.0.1:9/a"}),
                };
                let _ = ws.send(send(frame)).await;
                while let Some(Ok(m)) = ws.next().await {
                    let Message::Text(t) = m else { continue };
                    let call: Value = serde_json::from_str(&t).unwrap();
                    let _ = ws.send(send(json!({"type": "ping"}))).await;
                    let _ = ws.send(send(json!({"type": "something_new", "x": 1}))).await;
                    if act == Act::HelloThenDetachOnCall && call["action"] == "cdp" {
                        let _ = ws.send(send(json!({"type": "detached", "reason": "tab_closed"}))).await;
                        let _ = ws.close(None).await;
                        return;
                    }
                    let value = match call["action"].as_str().unwrap() {
                        "info" => json!({"tab": 7, "url": "http://127.0.0.1:9/a", "title": "A"}),
                        "detach" => json!({"detached": true}),
                        _ => json!(null),
                    };
                    let _ = ws.send(send(json!({"type": "result", "id": call["id"], "ok": true, "value": value}))).await;
                    if call["action"] == "detach" {
                        let _ = ws.close(None).await;
                        return;
                    }
                }
            });
            Ok(())
        })
    }

    const GOOD: &str = "chrome-extension://fgififcapjiaemdealhicdjabofplffh";

    fn opts(opener: Opener, secs: u64) -> ExternalOptions {
        ExternalOptions { timeout: Duration::from_secs(secs), opener }
    }

    #[test]
    fn nonce_and_url_follow_the_protocol() {
        let n = new_nonce();
        assert!((16..=128).contains(&n.len()), "{n}");
        assert!(n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "{n}");
        assert_ne!(n, new_nonce());
        let u = connect_url(EXTENSION_ID, "ws://127.0.0.1:5/ext/x", "Log in & out", "abc");
        assert_eq!(
            u,
            "chrome-extension://fgififcapjiaemdealhicdjabofplffh/connect.html?relay=ws%3A%2F%2F127.0.0.1%3A5%2Fext%2Fx&run=Log%20in%20%26%20out&nonce=abc"
        );
        assert_eq!(run_label("  "), "Commonshell test");
        assert_eq!(run_label(&"x".repeat(300)).chars().count(), 200);
    }

    #[tokio::test]
    async fn hello_connects_and_calls_work() {
        let link = connect("Shop", None, &opts(fake_extension(GOOD, Act::Hello, None), 5)).await.unwrap();
        assert_eq!(link.hello, Hello { tab: 7, url: "http://127.0.0.1:9/a".into() });
        // Pings and unknown frames between results are ignored.
        let info = link.call("info", json!({}), Duration::from_secs(5)).await.unwrap();
        assert_eq!(info["title"], "A");
        let info = link.call("info", json!({}), Duration::from_secs(5)).await.unwrap();
        assert_eq!(info["tab"], 7);
        link.close().await;
        assert!(link.ended().is_some());
    }

    #[tokio::test]
    async fn deny_fails_at_once() {
        let started = Instant::now();
        let err = connect("Shop", None, &opts(fake_extension(GOOD, Act::Deny, None), 30)).await.unwrap_err();
        assert_eq!(err.to_string(), "you denied the test run in Chrome");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn times_out_with_install_steps() {
        let opener: Opener = Arc::new(|_: &str| Ok(()));
        let err = connect("Shop", None, &opts(opener, 1)).await.unwrap_err().to_string();
        assert!(err.starts_with("Chrome didn't connect within 1 s"), "{err}");
        assert!(err.contains("chrome://extensions") && err.contains("Load unpacked") && err.contains("apps/browser-extension"), "{err}");
    }

    #[tokio::test]
    async fn a_failing_opener_fails_the_run() {
        let opener: Opener = Arc::new(|_: &str| bail!("no Chrome"));
        let err = format!("{:#}", connect("Shop", None, &opts(opener, 5)).await.unwrap_err());
        assert!(err.contains("opening the Commonshell connect page") && err.contains("no Chrome"), "{err}");
    }

    #[tokio::test]
    async fn wrong_origin_is_refused() {
        // Only ever a web page's origin: refused with 403, so nothing connects.
        let err = connect("Shop", None, &opts(fake_extension("https://evil.test", Act::Hello, None), 2))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("Chrome didn't connect"), "{err}");
        let other = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let err = connect("Shop", None, &opts(fake_extension(other, Act::Hello, None), 2)).await.unwrap_err().to_string();
        assert!(err.starts_with("Chrome didn't connect"), "{err}");
    }

    #[tokio::test]
    async fn bad_upgrades_are_refused_and_the_real_one_still_works() {
        for bad in [("origin", "https://evil.test"), ("path", "other"), ("host", "localhost:1"), ("origin", "null")] {
            let link = connect("Shop", None, &opts(fake_extension(GOOD, Act::Hello, Some(bad)), 5)).await.unwrap();
            assert_eq!(link.hello.tab, 7, "{bad:?}");
            link.close().await;
        }
    }

    #[tokio::test]
    async fn wrong_nonce_or_version_is_refused() {
        let err = connect("Shop", None, &opts(fake_extension(GOOD, Act::WrongNonce, None), 5)).await.unwrap_err();
        assert_eq!(err.to_string(), "refused the extension's connection: wrong nonce");
        let err = connect("Shop", None, &opts(fake_extension(GOOD, Act::WrongVersion, None), 5)).await.unwrap_err();
        assert!(err.to_string().contains("protocol version 2"), "{err}");
    }

    #[tokio::test]
    async fn the_tab_must_match_tab() {
        let link = connect("Shop", Some("7"), &opts(fake_extension(GOOD, Act::Hello, None), 5)).await.unwrap();
        link.close().await;
        let link = connect("Shop", Some("http://127.0.0.1:9/"), &opts(fake_extension(GOOD, Act::Hello, None), 5)).await.unwrap();
        link.close().await;
        let err = connect("Shop", Some("https://shop.test"), &opts(fake_extension(GOOD, Act::Hello, None), 5))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("you allowed tab 7") && err.contains("--tab asked for \"https://shop.test\""), "{err}");
    }

    #[tokio::test]
    async fn detached_ends_the_run_with_its_reason() {
        let link = connect("Shop", None, &opts(fake_extension(GOOD, Act::HelloThenDetachOnCall, None), 5)).await.unwrap();
        let err = link.call("cdp", json!({"method": "Runtime.evaluate"}), Duration::from_secs(5)).await.unwrap_err();
        assert!(err.downcast_ref::<Detached>().is_some());
        let msg = err.to_string();
        assert!(msg.starts_with("Chrome ended the test run: tab closed"), "{msg}");
        assert!(msg.contains("doesn't reconnect"), "{msg}");
        // Every later call fails the same way, at once.
        let err = link.call("info", json!({}), Duration::from_secs(5)).await.unwrap_err().to_string();
        assert!(err.contains("tab closed"), "{err}");
        assert_eq!(detached_reason("canceled_by_user").split(" (").next(), Some("canceled by user"));
        assert_eq!(detached_reason("forbidden_url").split(" (").next(), Some("forbidden url"));
        assert_eq!(detached_reason("stopped_by_user").split(" (").next(), Some("stopped by user"));
    }

    #[tokio::test]
    async fn a_tab_closed_mid_run_stops_the_runner_at_once() {
        use super::super::runner::Runner;
        use super::super::side::{SideCommand, SideTest};
        let link = connect("Shop", None, &opts(fake_extension(GOOD, Act::HelloThenDetachOnCall, None), 5)).await.unwrap();
        let wd = super::super::webdriver::Session::external(link);
        let shots = tempfile::tempdir().unwrap();
        let test = SideTest {
            name: "t".into(),
            commands: [("verifyTitle", "Shop", ""), ("click", "id=buy", ""), ("assertText", "id=h", "x")]
                .iter()
                .map(|(c, t, v)| SideCommand::new(c, t, v))
                .collect(),
            ..Default::default()
        };
        let started = Instant::now();
        // A long implicit wait: the run must not sit in retries once the tab is gone.
        let out = Runner::new(&wd, "http://shop.test", Duration::from_secs(20), shots.path()).run(&test).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
        assert!(!out.passed);
        assert_eq!(out.steps.len(), 1, "even a verify* failure ends the run when the tab is gone");
        let err = out.steps[0].error.as_deref().unwrap();
        assert!(err.contains("Chrome ended the test run: tab closed"), "{err}");
        assert!(wd.ended().is_some());
        wd.close().await.unwrap();
    }

    #[tokio::test]
    async fn listens_on_loopback_only() {
        // The URL handed to Chrome names 127.0.0.1, and only that address answers.
        let seen = Arc::new(Mutex::new(String::new()));
        let s = seen.clone();
        let opener: Opener = Arc::new(move |u: &str| {
            *s.lock().unwrap() = u.to_string();
            Ok(())
        });
        let _ = connect("Shop", None, &opts(opener, 1)).await;
        let (relay, nonce) = parse_url(&seen.lock().unwrap());
        assert!(relay.starts_with("ws://127.0.0.1:"), "{relay}");
        let path = relay.splitn(4, '/').nth(3).unwrap();
        assert!(path.starts_with("ext/") && path.len() == 4 + 36, "{path}");
        assert!(nonce.len() >= 16);
    }
}
