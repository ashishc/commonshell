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

/// This browser's identity on the network (its key is kept by the page).
pub struct Device {
    endpoint: Endpoint,
}

impl Device {
    /// With `secret`, the same identity as before (the Mac trusts it by its
    /// id); without, a new one. Relays and address lookup are n0's.
    pub async fn start(secret: Option<[u8; 32]>) -> Result<Self> {
        Self::start_with(secret, true).await
    }

    /// `relay: false` for tests on one machine (direct addresses only).
    pub async fn start_with(secret: Option<[u8; 32]>, relay: bool) -> Result<Self> {
        let key = match secret {
            Some(bytes) => SecretKey::from_bytes(&bytes),
            None => SecretKey::generate(),
        };
        let builder = if relay {
            Endpoint::builder(presets::N0)
        } else {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
        };
        let endpoint = builder
            .secret_key(key)
            .bind()
            .await
            .context("starting the secure link")?;
        Ok(Self { endpoint })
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
        Ok(Mac {
            id: invite.addr.id.to_string(),
            name: reply.name,
            addr: invite.addr,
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

#[cfg(test)]
mod tests;
