//! Phone side: one connection to a paired desktop, with request/response calls
//! and pushed session events.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use iroh::endpoint::Connection;
use cs_sync::Node;
use serde_json::{Value, json};
use tokio::sync::{Mutex, oneshot};

use crate::{ALPN_SESSION, read_frame, write_frame};

const CALL_TIMEOUT: Duration = Duration::from_secs(90);

type Pending = Arc<StdMutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

pub struct RemoteClient {
    conn: Connection,
    send: Mutex<iroh::endpoint::SendStream>,
    pending: Pending,
    next: AtomicU64,
    /// The stream ended; the connection itself may close a moment later.
    ended: Arc<AtomicBool>,
}

impl RemoteClient {
    /// Connect to paired desktop `peer`. `on_event` gets each pushed session
    /// event, and `{"type": "disconnected"}` when the connection ends.
    pub async fn connect(
        node: &Node,
        peer: &str,
        on_event: impl Fn(Value) + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::connect_within(node, peer, Duration::from_secs(30), on_event).await
    }

    /// Like [`RemoteClient::connect`], giving up after `limit`.
    pub async fn connect_within(
        node: &Node,
        peer: &str,
        limit: Duration,
        on_event: impl Fn(Value) + Send + Sync + 'static,
    ) -> Result<Self> {
        let conn = node.connect_within(peer, ALPN_SESSION, limit).await?;
        let (send, mut recv) = conn.open_bi().await.context("opening the session stream")?;
        let pending: Pending = Arc::default();
        let ended_flag = Arc::new(AtomicBool::new(false));
        {
            let pending = pending.clone();
            let ended_flag = ended_flag.clone();
            tokio::spawn(async move {
                let ended = loop {
                    match read_frame(&mut recv).await {
                        Ok(Some(frame)) => {
                            if let Some(event) = frame.get("event") {
                                on_event(event.clone());
                                continue;
                            }
                            let Some(id) = frame["id"].as_u64() else {
                                continue;
                            };
                            let Some(tx) = pending.lock().unwrap().remove(&id) else {
                                continue;
                            };
                            let result = if frame["ok"] == true {
                                Ok(frame["value"].clone())
                            } else {
                                Err(anyhow!(
                                    "{}",
                                    frame["error"]
                                        .as_str()
                                        .unwrap_or("the desktop refused the request")
                                ))
                            };
                            let _ = tx.send(result);
                        }
                        Ok(None) => break "the desktop closed the connection".to_string(),
                        Err(e) => break format!("{e:#}"),
                    }
                };
                for (_, tx) in pending.lock().unwrap().drain() {
                    let _ = tx.send(Err(anyhow!("{ended}")));
                }
                // The stream can end before the connection does: `is_closed`
                // says so at once, so the next call reconnects. (The connection
                // isn't closed here, to keep the desktop's reason, see `was_refused`.)
                ended_flag.store(true, Ordering::SeqCst);
                on_event(json!({"type": "disconnected", "reason": ended}));
            });
        }
        Ok(Self {
            conn,
            send: Mutex::new(send),
            pending,
            next: AtomicU64::new(1),
            ended: ended_flag,
        })
    }

    /// Run a session command on the desktop (see `PHONE_COMMANDS`).
    pub async fn call(&self, name: &str, args: Value) -> Result<Value> {
        self.call_within(name, args, CALL_TIMEOUT).await
    }

    /// Like [`RemoteClient::call`], giving up after `limit` (a connection
    /// that went quiet while the phone slept can look open for a while).
    pub async fn call_within(&self, name: &str, args: Value, limit: Duration) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let frame = json!({"id": id, "name": name, "args": args});
        if let Err(e) = write_frame(&mut *self.send.lock().await, &frame).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(e.context("the desktop is not reachable"));
        }
        match tokio::time::timeout(limit, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(anyhow!("the connection to the desktop ended")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(anyhow!("the desktop did not answer in time"))
            }
        }
    }

    /// The connection has ended; connect again to continue.
    pub fn is_closed(&self) -> bool {
        self.ended.load(Ordering::SeqCst) || self.conn.close_reason().is_some()
    }

    /// The desktop no longer trusts this device (it was removed there, or
    /// never paired): reconnecting won't help, pairing again will.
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
