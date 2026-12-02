//! The phone web app's link to a paired Mac: pairing (`commonshell/pair/1`,
//! as `cs_sync`) and continuing sessions (`commonshell/session/1`, as
//! `cs_remote`), on iroh's browser build. This device pairs as *session
//! only*: the Mac trusts it but never syncs its store with it.
//!
//! The core here is plain Rust (tested natively against the real Mac side);
//! `web` wraps it for JavaScript.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use iroh::{Endpoint, EndpointAddr, RelayMode, SecretKey};
use n0_future::time::timeout;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc, oneshot};

#[cfg(target_arch = "wasm32")]
mod web;

pub const ALPN_PAIR: &[u8] = b"commonshell/pair/1";
pub const ALPN_SESSION: &[u8] = b"commonshell/session/1";
/// Agents connecting to a browser that shows a connection code (`browser` below).
pub const ALPN_BROWSER: &[u8] = b"commonshell/browser/1";
/// AI agents handing the Mac tasks (`cs_remote::AgentServer`). New, so no
/// old name: a Mac without it refuses the connection.
pub const ALPN_AGENT: &[u8] = b"commonshell/agent/1";

/// The names from before the rename, as in `cs_core::legacy` (a test checks
/// they agree): a Mac on an older version only speaks these.
pub mod legacy {
    pub const ALPN_PAIR: &[u8] = b"pathfinder/pair/1"; // rename:keep
    pub const ALPN_SESSION: &[u8] = b"pathfinder/session/1"; // rename:keep
    pub const INVITE_PREFIX: &str = "pf1."; // rename:keep
}

/// Connect on `alpn`, offering `old` too, so a Mac on an older version answers.
async fn connect(endpoint: &Endpoint, addr: EndpointAddr, alpn: &[u8], old: &[u8]) -> Result<Connection> {
    let opts = iroh::endpoint::ConnectOptions::new().with_additional_alpns(vec![old.to_vec()]);
    Ok(endpoint.connect_with_opts(addr, alpn, opts).await?.await?)
}

const MAX_FRAME: usize = 16 << 20;
const PAIR_TIMEOUT: Duration = Duration::from_secs(30);
const CALL_TIMEOUT: Duration = Duration::from_secs(90);

/// What the Mac shows to pair with it (`cs_sync::Invite`): `cs1.` and
/// base64url JSON. The code may also come as a link with it after `#pair=`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Invite {
    pub addr: EndpointAddr,
    pub token: String,
    pub name: String,
    #[serde(default)]
    pub relay_token: Option<String>,
}

impl Invite {
    pub fn decode(code: &str) -> Result<Self> {
        let code = code.trim();
        let code = code.rsplit_once("#pair=").map_or(code, |(_, c)| c);
        let body = code
            .strip_prefix("cs1.")
            .or_else(|| code.strip_prefix(legacy::INVITE_PREFIX))
            .context("not a pairing code")?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .context("pairing code is damaged")?;
        serde_json::from_slice(&bytes).context("pairing code is damaged")
    }
}

/// A paired Mac: how to reach it, and its name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mac {
    pub id: String,
    pub name: String,
    pub addr: EndpointAddr,
    /// The Mac's own relay, when it isn't on n0's: use it here too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relays: Option<Relays>,
}

#[derive(Serialize)]
struct PairRequest<'a> {
    token: &'a str,
    name: &'a str,
    session_only: bool,
}

#[derive(Deserialize)]
struct PairReply {
    ok: bool,
    name: String,
    error: Option<String>,
}

/// Which relay helps peers find each other through firewalls. It forwards
/// end-to-end encrypted packets only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relay {
    /// n0's public relays (the default; a third party).
    Public,
    /// A relay you run (`iroh-relay`), by its URL.
    Own(String),
    /// None: direct addresses only (tests on one machine).
    Off,
}

impl Relay {
    /// The relay a connection code's browser is on: the one to dial through.
    pub fn of_code(code: &str) -> Self {
        let Ok(c) = LinkCode::decode(code) else { return Relay::Public };
        match c.addr.relay_urls().next() {
            Some(url) if !is_public(url.as_str()) => Relay::Own(url.to_string()),
            _ => Relay::Public,
        }
    }
}

/// "This computer": the relay Commonshell runs on the same computer
/// (`cs relay`; `cs test` starts it too), so nothing leaves it.
pub const LOCAL_RELAY: &str = "http://127.0.0.1:3340";

/// A relay on this computer (127.0.0.1, ::1 or localhost).
pub fn is_local(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = if let Some(v6) = rest.strip_prefix('[') { v6.split(']').next().unwrap_or("") } else { rest.split(['/', ':']).next().unwrap_or("") };
    matches!(host.trim_end_matches('.'), "127.0.0.1" | "::1" | "localhost")
}

/// One of n0's public relays (`*.relay.n0.iroh.link` and the like).
pub fn is_public(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', ':']).next().unwrap_or("").trim_end_matches('.');
    host.ends_with(".iroh.link") || host.ends_with(".iroh.network")
}

/// Your own iroh relay instead of n0's public ones: its URLs, and the token it
/// asks for (iroh-relay `access.shared_token`), if any.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Relays {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl Relays {
    /// The relay map these URLs make; https only, except plain http on this
    /// computer (an `iroh-relay --dev` for trying it out).
    pub fn map(&self) -> Result<iroh::RelayMap> {
        if self.urls.is_empty() {
            bail!("no relay URL given");
        }
        let mut urls = vec![];
        for raw in &self.urls {
            let url: iroh::RelayUrl = raw.trim().parse().with_context(|| format!("{raw:?} is not a relay URL"))?;
            let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
            if url.scheme() != "https" && !(url.scheme() == "http" && local) {
                bail!("the relay must use https:// (plain http only for one on this computer): {raw}");
            }
            urls.push(url);
        }
        let map = iroh::RelayMap::from_iter(urls);
        Ok(match self.token.as_deref().filter(|t| !t.is_empty()) {
            Some(t) => map.with_auth_token(t),
            None => map,
        })
    }
}

/// The relays in `addr` that aren't n0's public ones: the Mac's own relay.
pub fn own_relays_of(addr: &EndpointAddr, token: Option<String>) -> Option<Relays> {
    let n0: Vec<iroh::RelayUrl> = RelayMode::Default.relay_map().urls();
    let urls: Vec<String> = addr.relay_urls().filter(|u| !n0.contains(u)).map(|u| u.to_string()).collect();
    (!urls.is_empty()).then_some(Relays { urls, token })
}

/// Which relays a device uses.
#[derive(Debug, Clone)]
pub enum RelayChoice {
    /// None: direct addresses only (tests on one machine).
    Off,
    /// n0's public relays and address lookup.
    N0,
    /// Only these; nothing goes to n0.
    Own(Relays),
}

/// This browser's identity on the network (its key is kept by the page).
pub struct Device {
    endpoint: Endpoint,
    relay: bool,
    /// The relay the person hosts, when not the public ones.
    own: Option<String>,
    /// The connection code's token and the name agents see (`listen`).
    link: StdMutex<Option<(String, String)>>,
}

impl Device {
    /// With `secret`, the same identity as before (the Mac trusts it by its
    /// id); without, a new one. Relays and address lookup are n0's.
    pub async fn start(secret: Option<[u8; 32]>) -> Result<Self> {
        Self::start_with(secret, true).await
    }

    /// `relay: false` for tests on one machine (direct addresses only).
    pub async fn start_with(secret: Option<[u8; 32]>, relay: bool) -> Result<Self> {
        Self::start_relays(secret, if relay { RelayChoice::N0 } else { RelayChoice::Off }).await
    }

    /// On `relay`: n0's public relays, a relay you host (its URL), or none.
    pub async fn start_on(secret: Option<[u8; 32]>, relay: Relay) -> Result<Self> {
        Self::start_relays(secret, match relay {
            Relay::Public => RelayChoice::N0,
            Relay::Off => RelayChoice::Off,
            Relay::Own(url) => RelayChoice::Own(Relays { urls: vec![url], token: None }),
        })
        .await
    }

    /// Start on the given relays.
    pub async fn start_relays(secret: Option<[u8; 32]>, relays: RelayChoice) -> Result<Self> {
        Self::start_trusting(secret, relays, vec![]).await
    }

    /// Like [`Self::start_relays`], also trusting `extra_roots` for the relay's
    /// TLS (a private CA; browsers use their own trust store instead).
    pub async fn start_trusting(
        secret: Option<[u8; 32]>,
        relays: RelayChoice,
        extra_roots: Vec<rustls_pki_types::CertificateDer<'static>>,
    ) -> Result<Self> {
        let key = match secret {
            Some(bytes) => SecretKey::from_bytes(&bytes),
            None => SecretKey::generate(),
        };
        // A relay of your own goes in connection codes at once (see `listen`).
        let own = match &relays { RelayChoice::Own(r) => r.urls.first().cloned(), _ => None };
        let relay = !matches!(relays, RelayChoice::Off);
        let builder = match relays {
            RelayChoice::N0 => Endpoint::builder(presets::N0),
            RelayChoice::Off => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
            RelayChoice::Own(r) => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(r.map()?)),
        };
        let builder = if extra_roots.is_empty() {
            builder
        } else {
            builder.ca_tls_config(iroh::tls::CaTlsConfig::embedded().with_extra_roots(extra_roots))
        };
        // Behind an HTTP(S) proxy with no UDP (agent sandboxes, corporate
        // networks), relay and address lookup go through the proxy, so the
        // link still works over the relay. A browser has its own proxy.
        #[cfg(not(target_arch = "wasm32"))]
        let builder = builder.proxy_from_env();
        let endpoint = builder
            .secret_key(key)
            .bind()
            .await
            .context("starting the secure link")?;
        Ok(Self { endpoint, relay, own, link: StdMutex::new(None) })
    }

    /// Leave the network: connections end and `accept` returns `None`.
    pub async fn shutdown(&self) {
        self.endpoint.close().await;
    }

    /// Close the endpoint and its connections.
    pub async fn close(&self) {
        self.endpoint.close().await;
    }

    pub fn secret(&self) -> [u8; 32] {
        self.endpoint.secret_key().to_bytes()
    }

    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// Pair with the Mac that showed `code`, as a session-only device.
    pub async fn pair(&self, code: &str, name: &str) -> Result<Mac> {
        let invite = Invite::decode(code)?;
        if invite.addr.id == self.endpoint.id() {
            bail!("that pairing code is from this device");
        }
        let run = async {
            let conn = connect(&self.endpoint, invite.addr.clone(), ALPN_PAIR, legacy::ALPN_PAIR).await?;
            let (mut send, mut recv) = conn.open_bi().await?;
            let req = PairRequest {
                token: &invite.token,
                name,
                session_only: true,
            };
            write_frame(&mut send, &serde_json::to_vec(&req)?).await?;
            send.finish()?;
            let reply: PairReply = serde_json::from_slice(
                &read_frame(&mut recv)
                    .await?
                    .context("the Mac closed the connection")?,
            )?;
            conn.close(0u32.into(), b"paired");
            anyhow::Ok(reply)
        };
        let reply = timeout(PAIR_TIMEOUT, run)
            .await
            .context("timed out reaching the Mac")??;
        if !reply.ok {
            bail!("pairing refused: {}", reply.error.unwrap_or_default());
        }
        let relays = own_relays_of(&invite.addr, invite.relay_token.clone());
        Ok(Mac {
            id: invite.addr.id.to_string(),
            name: reply.name,
            addr: invite.addr,
            relays,
        })
    }

    /// Connect to a paired Mac, giving up after `limit`.
    pub async fn connect(&self, mac: &EndpointAddr, limit: Duration) -> Result<Session> {
        let conn = timeout(limit, connect(&self.endpoint, mac.clone(), ALPN_SESSION, legacy::ALPN_SESSION))
            .await
            .context("timed out reaching the Mac")??;
        let (send, recv) = conn.open_bi().await.context("opening the session stream")?;
        Ok(Session::start(conn, send, recv))
    }
}

impl Device {
    /// Pair with the Mac that showed `code`, as an *agent*: on the agent
    /// protocol only, so the Mac lets this key submit tasks and read their
    /// results, and nothing else (it is never trusted as a device).
    pub async fn pair_agent(&self, code: &str, name: &str) -> Result<Mac> {
        let invite = Invite::decode(code)?;
        if invite.addr.id == self.endpoint.id() {
            bail!("that pairing code is from this device");
        }
        let run = async {
            let session = self.connect_agent(&invite.addr, PAIR_TIMEOUT).await?;
            let reply = session.call("pair", json!({"token": invite.token, "name": name}), Some(PAIR_TIMEOUT)).await;
            session.close();
            reply
        };
        let reply = timeout(PAIR_TIMEOUT, run)
            .await
            .context("timed out reaching the Mac")?
            .context("pairing refused")?;
        Ok(Mac {
            id: invite.addr.id.to_string(),
            name: reply["name"].as_str().unwrap_or("Mac").to_string(),
            relays: own_relays_of(&invite.addr, invite.relay_token.clone()),
            addr: invite.addr,
        })
    }

    /// Connect to a Mac on the agent protocol, giving up after `limit`.
    pub async fn connect_agent(&self, mac: &EndpointAddr, limit: Duration) -> Result<Session> {
        let dial = async { anyhow::Ok(self.endpoint.connect(mac.clone(), ALPN_AGENT).await?) };
        let conn = timeout(limit, dial).await.context("timed out reaching the Mac")??;
        let (send, recv) = conn.open_bi().await.context("opening the agent stream")?;
        Ok(Session::start(conn, send, recv))
    }
}

type Pending = Arc<StdMutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

/// One connection to a paired Mac: calls, and the events it pushes.
pub struct Session {
    conn: Connection,
    send: Mutex<SendStream>,
    pending: Pending,
    next: AtomicU64,
    ended: Arc<AtomicBool>,
    events: Mutex<mpsc::UnboundedReceiver<Value>>,
}

impl Session {
    fn start(conn: Connection, send: SendStream, mut recv: RecvStream) -> Self {
        let pending: Pending = Arc::default();
        let ended = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::unbounded_channel();
        {
            let (pending, ended) = (pending.clone(), ended.clone());
            n0_future::task::spawn(async move {
                let reason = loop {
                    match read_frame(&mut recv).await {
                        Ok(Some(bytes)) => {
                            let Ok(frame) = serde_json::from_slice::<Value>(&bytes) else {
                                continue;
                            };
                            if let Some(event) = frame.get("event") {
                                let _ = tx.send(event.clone());
                                continue;
                            }
                            let Some(id) = frame["id"].as_u64() else {
                                continue;
                            };
                            let Some(reply) = pending.lock().unwrap().remove(&id) else {
                                continue;
                            };
                            let _ = reply.send(if frame["ok"] == true {
                                Ok(frame["value"].clone())
                            } else {
                                Err(anyhow!(
                                    "{}",
                                    frame["error"]
                                        .as_str()
                                        .unwrap_or("the Mac refused the request")
                                ))
                            });
                        }
                        Ok(None) => break "the Mac closed the connection".to_string(),
                        Err(e) => break format!("{e:#}"),
                    }
                };
                for (_, reply) in pending.lock().unwrap().drain() {
                    let _ = reply.send(Err(anyhow!("{reason}")));
                }
                ended.store(true, Ordering::SeqCst);
                let _ = tx.send(json!({"type": "disconnected", "reason": reason}));
            });
        }
        Self {
            conn,
            send: Mutex::new(send),
            pending,
            next: AtomicU64::new(1),
            ended,
            events: Mutex::new(rx),
        }
    }

    /// Run a session command on the Mac (see `cs_remote::PHONE_COMMANDS`).
    pub async fn call(&self, name: &str, args: Value, limit: Option<Duration>) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let frame = serde_json::to_vec(&json!({"id": id, "name": name, "args": args}))?;
        if let Err(e) = write_frame(&mut *self.send.lock().await, &frame).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(e.context("the Mac is not reachable"));
        }
        match timeout(limit.unwrap_or(CALL_TIMEOUT), rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(anyhow!("the connection to the Mac ended")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(anyhow!("the Mac did not answer in time"))
            }
        }
    }

    /// The next event the Mac pushed (`{"type": "disconnected"}` last), or
    /// `None` once there will be no more.
    pub async fn next_event(&self) -> Option<Value> {
        self.events.lock().await.recv().await
    }

    /// The path in use right now: `direct <ip:port>`, `relay <url>`, or
    /// `connecting` (for diagnostics; iroh moves to the best path itself).
    pub fn path(&self) -> String {
        let paths = self.conn.paths();
        let Some(p) = paths.iter().find(|p| p.is_selected()) else {
            return "connecting".into();
        };
        let kind = if p.is_relay() { "relay" } else { "direct" };
        format!("{kind} {:?}", p.remote_addr())
    }

    pub fn is_closed(&self) -> bool {
        self.ended.load(Ordering::SeqCst) || self.conn.close_reason().is_some()
    }

    /// The Mac no longer trusts this device: pair again.
    pub fn was_refused(&self) -> bool {
        self.conn.close_reason().is_some_and(|r| {
            let text = r.to_string();
            text.contains("not paired") || text.contains("revoked")
        })
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

async fn write_frame(send: &mut SendStream, bytes: &[u8]) -> Result<()> {
    send.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    send.write_all(bytes).await?;
    Ok(())
}

/// The next frame, or `None` when the other side finished the stream.
async fn read_frame(recv: &mut RecvStream) -> Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match recv.read_exact(&mut len).await {
        Ok(()) => {}
        Err(iroh::endpoint::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(e).context("connection lost"),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        bail!("frame too large ({len} bytes)");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await.context("connection lost")?;
    Ok(Some(buf))
}

// ------------------------------------------------------------ browser link
//
// The Commonshell Browser Link extension shows a connection code: `csb1.` and
// base64url JSON `{addr, token, name}`. Whoever has it (an agent's MCP server,
// `cs test --target remote`) dials the browser on ALPN_BROWSER and says
// `hello {token}` first; then it calls the extension like a session
// (`{"id","name","args"}` → `{"id","ok","value"|"error"}`). The browser still
// asks its person before any run.

pub const LINK_PREFIX: &str = "csb1.";
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// What a browser's connection code holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkCode {
    pub addr: EndpointAddr,
    pub token: String,
    pub name: String,
}

impl LinkCode {
    pub fn encode(&self) -> String {
        format!("{LINK_PREFIX}{}", URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default()))
    }

    pub fn decode(code: &str) -> Result<Self> {
        let body = code
            .trim()
            .strip_prefix(LINK_PREFIX)
            .context("not a browser connection code (it starts with csb1.)")?;
        let bytes = URL_SAFE_NO_PAD.decode(body).context("the connection code is damaged")?;
        serde_json::from_slice(&bytes).context("the connection code is damaged")
    }
}

/// An agent connected to this browser, after its `hello` matched the token.
pub struct Incoming {
    conn: Connection,
    send: Mutex<SendStream>,
    recv: Mutex<RecvStream>,
    peer: String,
    client: String,
}

impl Device {
    /// Connected to its relay now (agents can reach it through it).
    pub fn relay_up(&self) -> bool {
        self.endpoint.addr().relay_urls().next().is_some()
    }

    /// Take agents' connections, and return this browser's connection code
    /// (`token` is the secret in it). Calling it again with a new token makes
    /// old codes useless for new connections.
    pub async fn listen(&self, token: &str, name: &str) -> Result<String> {
        *self.link.lock().unwrap() = Some((token.to_string(), name.to_string()));
        self.endpoint.set_alpns(vec![ALPN_BROWSER.to_vec()]);
        let mut addr = self.endpoint.addr();
        if let Some(url) = &self.own {
            // A relay of your own goes in the code at once, answering or not:
            // agents dial it, and the extension shows whether it's up.
            addr = addr.with_relay_url(url.parse().with_context(|| format!("bad relay URL {url}"))?);
        } else if self.relay {
            // The code should carry the home relay, the way in from anywhere.
            let _ = timeout(Duration::from_secs(10), self.endpoint.online()).await;
        }
        Ok(LinkCode { addr, token: token.to_string(), name: name.to_string() }.encode())
    }

    /// The next agent whose `hello` carries the current token; others are
    /// refused and skipped. `None` once the endpoint is closed.
    pub async fn accept(&self) -> Option<Incoming> {
        loop {
            let incoming = self.endpoint.accept().await?;
            let hello = async {
                let conn = incoming.await?;
                let (mut send, mut recv) = conn.accept_bi().await?;
                let frame: Value =
                    serde_json::from_slice(&read_frame(&mut recv).await?.context("closed before hello")?)?;
                let id = frame["id"].clone();
                let (token, name) = self.link.lock().unwrap().clone().context("not listening")?;
                let ok = frame["name"] == "hello" && same(frame["args"]["token"].as_str().unwrap_or_default(), &token);
                let reply = if ok {
                    json!({"id": id, "ok": true, "value": {"name": name, "version": 1}})
                } else {
                    json!({"id": id, "ok": false, "error": "wrong connection code (the browser may have made a new one)"})
                };
                write_frame(&mut send, &serde_json::to_vec(&reply)?).await?;
                if !ok {
                    let _ = send.finish();
                    n0_future::time::sleep(Duration::from_millis(200)).await;
                    conn.close(1u32.into(), b"wrong code");
                    bail!("wrong code");
                }
                let peer = conn.remote_id().to_string();
                let client: String =
                    frame["args"]["client"].as_str().unwrap_or_default().trim().chars().take(80).collect();
                let client = if client.is_empty() { "An agent".to_string() } else { client };
                anyhow::Ok(Incoming { conn, send: Mutex::new(send), recv: Mutex::new(recv), peer, client })
            };
            if let Ok(Ok(agent)) = timeout(HELLO_TIMEOUT, hello).await {
                return Some(agent);
            }
        }
    }

    /// Connect to the browser showing `code`, as `client` (the name its person
    /// sees, e.g. "Claude Code"); also the browser's name.
    pub async fn dial(&self, code: &str, client: &str, limit: Duration) -> Result<(Session, String)> {
        let code = LinkCode::decode(code)?;
        let run = async {
            let conn = self.endpoint.connect(code.addr.clone(), ALPN_BROWSER).await?;
            let (send, recv) = conn.open_bi().await.context("opening the stream")?;
            anyhow::Ok(Session::start(conn, send, recv))
        };
        let session = timeout(limit, run).await.context("timed out reaching the browser (is it online?)")??;
        let hello = session.call("hello", json!({"token": code.token, "client": client}), Some(limit)).await?;
        Ok((session, hello["name"].as_str().unwrap_or(&code.name).to_string()))
    }
}

impl Incoming {
    /// The agent's device id.
    pub fn peer(&self) -> &str {
        &self.peer
    }

    /// What the agent calls itself (from its hello).
    pub fn client(&self) -> &str {
        &self.client
    }

    /// The next request `{"id","name","args"}`, or `None` when the agent left.
    pub async fn next_request(&self) -> Option<Value> {
        loop {
            let bytes = read_frame(&mut *self.recv.lock().await).await.ok()??;
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes)
                && v["id"].is_u64()
            {
                return Some(v);
            }
        }
    }

    /// Answer request `id`: `Ok(value)` or `Err(message)`.
    pub async fn reply(&self, id: u64, answer: Result<Value, String>) -> Result<()> {
        let frame = match answer {
            Ok(value) => json!({"id": id, "ok": true, "value": value}),
            Err(error) => json!({"id": id, "ok": false, "error": error}),
        };
        write_frame(&mut *self.send.lock().await, &serde_json::to_vec(&frame)?).await
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

/// Compare secrets in time that doesn't depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests;
