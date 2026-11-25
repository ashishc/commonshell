//! Browsers on other machines that agents can drive: the Commonshell browser
//! extension pairs like a phone, connects over the same end-to-end encrypted
//! peer-to-peer link, and attaches its browser (`remote_browser_attach`).
//! From then on the Mac sends it actions as pushed events
//! (`{"type": "browser_call", "call": 3, "action": "click", "args": {...}}`)
//! and the extension answers each with `remote_browser_result`. Agents reach
//! them through the app (`cs mcp`'s `remote_browser` tool).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

#[derive(Default)]
pub struct RemoteBrowsers {
    inner: Mutex<Inner>,
    next: AtomicU64,
}

#[derive(Default)]
struct Inner {
    /// Attached browsers by device id.
    browsers: HashMap<String, Attached>,
    /// Actions waiting for an answer: call id → (device, reply).
    pending: HashMap<u64, (String, oneshot::Sender<Result<Value>>)>,
}

struct Attached {
    name: String,
    info: Value,
    /// This attachment (a reconnect replaces it).
    seq: u64,
    calls: mpsc::UnboundedSender<Value>,
}

impl std::fmt::Debug for RemoteBrowsers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteBrowsers").finish_non_exhaustive()
    }
}

impl RemoteBrowsers {
    /// How long an action may take in the browser before the agent hears it timed out.
    pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);

    /// The longest wait a caller may ask for (a person approving a test run).
    pub const MAX_CALL_TIMEOUT: Duration = Duration::from_secs(600);

    /// Answer a `{"type": "remote_browser", "browser", "action", "args",
    /// "timeout_secs"?}` request from the app's local socket (`cs mcp`'s
    /// `remote_browser`, `cs test --target remote`): `{"ok", "value"|"error"}`.
    /// `list` lists the attached browsers.
    pub async fn serve_request(&self, event: &Value) -> Value {
        let action = event["action"].as_str().unwrap_or_default();
        if action == "list" {
            return json!({"ok": true, "value": {"browsers": self.list()}});
        }
        let browser = event["browser"].as_str();
        let args = event.get("args").cloned().unwrap_or_else(|| json!({}));
        let limit = event["timeout_secs"]
            .as_u64()
            .map(|s| Duration::from_secs(s.max(1)).min(Self::MAX_CALL_TIMEOUT))
            .unwrap_or(Self::CALL_TIMEOUT);
        match self.call(browser, action, args, limit).await {
            Ok(value) => json!({"ok": true, "value": value}),
            Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
        }
    }

    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The attached browsers: `[{"id", "name", ...info}]`.
    pub fn list(&self) -> Vec<Value> {
        let mut out: Vec<Value> = self
            .lock()
            .browsers
            .iter()
            .map(|(id, b)| {
                let mut v = b.info.clone();
                v["id"] = json!(id);
                v["name"] = json!(b.name);
                v
            })
            .collect();
        out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        out
    }

    /// Device `peer` attached its browser. Returns the attachment number and
    /// the actions to send it, until it detaches or attaches again.
    pub fn attach(&self, peer: &str, name: &str, info: Value) -> (u64, mpsc::UnboundedReceiver<Value>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let seq = self.next.fetch_add(1, Ordering::Relaxed);
        let old = self.lock().browsers.insert(
            peer.to_string(),
            Attached { name: name.trim().chars().take(80).collect(), info, seq, calls: tx },
        );
        drop(old); // its sender closes, which ends the old forwarder
        (seq, rx)
    }

    /// Attachment `seq` of `peer` ended (its connection closed): forget it and
    /// fail its unanswered actions.
    pub fn detach(&self, peer: &str, seq: u64) {
        let mut inner = self.lock();
        if inner.browsers.get(peer).is_some_and(|b| b.seq == seq) {
            inner.browsers.remove(peer);
            let gone: Vec<u64> = inner.pending.iter().filter(|(_, (p, _))| p == peer).map(|(id, _)| *id).collect();
            for id in gone {
                if let Some((_, reply)) = inner.pending.remove(&id) {
                    let _ = reply.send(Err(anyhow!("the browser disconnected")));
                }
            }
        }
    }

    /// The extension's answer to action `call`. Only the browser it was sent to may answer.
    pub fn answer(&self, peer: &str, call: u64, result: Result<Value>) -> Result<()> {
        let mut inner = self.lock();
        match inner.pending.get(&call) {
            Some((p, _)) if p == peer => {}
            _ => bail!("no such action waiting"),
        }
        if let Some((_, reply)) = inner.pending.remove(&call) {
            let _ = reply.send(result);
        }
        Ok(())
    }

    /// Run `action` in a browser: the one with id or name `browser`, or the
    /// only one attached.
    pub async fn call(&self, browser: Option<&str>, action: &str, args: Value, limit: Duration) -> Result<Value> {
        let (call, rx, peer) = {
            let mut inner = self.lock();
            let peer = pick(&inner.browsers, browser)?;
            let call = self.next.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel();
            let frame = json!({"type": "browser_call", "call": call, "action": action, "args": args});
            if inner.browsers[&peer].calls.send(frame).is_err() {
                bail!("the browser disconnected");
            }
            inner.pending.insert(call, (peer.clone(), tx));
            (call, rx, peer)
        };
        match tokio::time::timeout(limit, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(anyhow!("the browser disconnected")),
            Err(_) => {
                self.lock().pending.remove(&call);
                Err(anyhow!("the browser ({peer}) didn't finish `{action}` in {}s", limit.as_secs()))
            }
        }
    }
}

fn pick(browsers: &HashMap<String, Attached>, want: Option<&str>) -> Result<String> {
    let want = want.map(str::trim).filter(|w| !w.is_empty());
    match want {
        None if browsers.len() == 1 => Ok(browsers.keys().next().cloned().unwrap_or_default()),
        None if browsers.is_empty() => bail!(
            "no browser is connected. Install the Commonshell extension in the browser, \
             and pair it with the code from Commonshell → Settings → Phone"
        ),
        None => bail!("{} browsers are connected; say which with `browser` (see `list`)", browsers.len()),
        Some(w) => {
            if browsers.contains_key(w) {
                return Ok(w.to_string());
            }
            let named: Vec<&String> =
                browsers.iter().filter(|(_, b)| b.name.eq_ignore_ascii_case(w)).map(|(id, _)| id).collect();
            match named.as_slice() {
                [one] => Ok((*one).clone()),
                [] => bail!("no connected browser is called `{w}`"),
                _ => bail!("several browsers are called `{w}`; use its id"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn actions_go_to_the_browser_and_come_back() {
        let b = RemoteBrowsers::new();
        assert!(b.call(None, "tabs", json!({}), RemoteBrowsers::CALL_TIMEOUT).await.unwrap_err().to_string().contains("no browser"));
        let (seq, mut rx) = b.attach("dev1", "Work laptop", json!({"agent": "Chrome"}));
        let b2 = b.clone();
        let answering = tokio::spawn(async move {
            let call = rx.recv().await.unwrap();
            assert_eq!((call["type"].as_str(), call["action"].as_str()), (Some("browser_call"), Some("tabs")));
            let id = call["call"].as_u64().unwrap();
            assert!(b2.answer("someone-else", id, Ok(json!(1))).is_err(), "only that browser may answer");
            b2.answer("dev1", id, Ok(json!({"tabs": []}))).unwrap();
        });
        let v = b.call(Some("work laptop"), "tabs", json!({}), RemoteBrowsers::CALL_TIMEOUT).await.unwrap();
        assert_eq!(v, json!({"tabs": []}));
        answering.await.unwrap();
        assert_eq!(b.list()[0]["agent"], "Chrome");

        // A pending action fails when the browser goes away.
        let b3 = b.clone();
        let waiting = tokio::spawn(async move { b3.call(None, "read", json!({}), RemoteBrowsers::CALL_TIMEOUT).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        b.detach("dev1", seq);
        assert!(waiting.await.unwrap().unwrap_err().to_string().contains("disconnected"));
        assert!(b.list().is_empty());
    }

    #[tokio::test]
    async fn a_reconnect_replaces_the_old_attachment() {
        let b = RemoteBrowsers::new();
        let (old, _rx1) = b.attach("dev1", "Laptop", json!({}));
        let (_new, _rx2) = b.attach("dev1", "Laptop", json!({}));
        b.detach("dev1", old); // the old connection closing late
        assert_eq!(b.list().len(), 1, "the new attachment stays");
        assert!(b.call(None, "x", json!({}), Duration::from_millis(50)).await.unwrap_err().to_string().contains("didn't finish"));
    }
}
