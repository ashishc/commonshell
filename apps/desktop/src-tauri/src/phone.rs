//! The phone app: no agents run here. Session commands from the UI go to the
//! paired Mac over the peer-to-peer link (`pf_remote`), and its chat events
//! come back as the same `session` events the desktop window gets. Connecting
//! wakes the Mac when it sleeps and the phone is on its network, tells the UI
//! when Pathfinder simply isn't open on the Mac, and keeps retrying until the
//! Mac is back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use pf_remote::RemoteClient;
use pf_remote::wake::{self, Reach};
use pf_sync::{Invite, Node};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;

use crate::AppState;

/// How long to keep trying (and waking the Mac) before giving up.
const PATIENCE: Duration = Duration::from_secs(40);

pub struct Phone {
    client: Mutex<Option<Arc<RemoteClient>>>,
    /// The last link state sent to the UI, for a view that opens later.
    link: std::sync::Mutex<Value>,
    /// The Mac's wake details, learned on connect, for when it sleeps.
    wake_file: PathBuf,
    /// A background retry loop is running.
    retrying: AtomicBool,
}

pub fn init(app: &tauri::App) -> Result<()> {
    let wake_file = pf_core::config::data_dir()?.join("mac-wake.json");
    app.manage(Phone {
        client: Mutex::new(None),
        link: std::sync::Mutex::new(json!({"state": "connecting", "mac": null, "error": null})),
        wake_file,
        retrying: AtomicBool::new(false),
    });
    Ok(())
}

/// The sync node starts in the background; wait briefly for it.
async fn node(slot: &Arc<OnceLock<Arc<Node>>>) -> Result<Arc<Node>> {
    for _ in 0..100 {
        if let Some(n) = slot.get() {
            return Ok(n.clone());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(anyhow!("the secure link didn't start; restart the app"))
}

/// The paired Mac: the most recently paired device that isn't revoked.
async fn mac(node: &Node) -> Result<Option<(String, String)>> {
    let mut paired = node.paired().await?;
    paired.sort_by(|a, b| b.added_at.cmp(&a.added_at));
    Ok(paired.into_iter().next().map(|d| (d.id, d.name)))
}

fn status(app: &AppHandle, state: &str, mac_name: Option<&str>, error: Option<&str>) {
    let link = json!({"state": state, "mac": mac_name, "error": error});
    if let Some(phone) = app.try_state::<Phone>() {
        *phone.link.lock().unwrap_or_else(|e| e.into_inner()) = link.clone();
    }
    let _ = app.emit("phone", link);
}

/// One connection attempt; short, so the UI can say what's wrong quickly.
const QUICK: Duration = Duration::from_secs(6);
/// How often the background retry looks for the Mac.
const RETRY_EVERY: Duration = Duration::from_secs(4);

impl Phone {
    /// The live connection, if any.
    async fn current(&self) -> Option<Arc<RemoteClient>> {
        self.client
            .lock()
            .await
            .as_ref()
            .filter(|c| !c.is_closed())
            .cloned()
    }

    /// What the Mac said about itself last time: `{"targets": [...], "addrs": [...]}`.
    fn mac_info(&self) -> Value {
        let saved: Value = std::fs::read(&self.wake_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // Older saves held only the wake targets.
        if saved.is_array() {
            json!({"targets": saved})
        } else {
            saved
        }
    }

    fn wake_targets(&self) -> Option<Value> {
        let t = self.mac_info()["targets"].clone();
        t.as_array().is_some_and(|a| !a.is_empty()).then_some(t)
    }

    /// Where to look for the Mac: the addresses it reported last time (current
    /// even after its IP changed) and the ones from pairing.
    async fn mac_addrs(&self, node: &Node, id: &str) -> Vec<std::net::SocketAddr> {
        let mut addrs: Vec<std::net::SocketAddr> = self.mac_info()["addrs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_str()?.parse().ok())
            .collect();
        for a in node.peer_ip_addrs(id).await.unwrap_or_default() {
            if !addrs.contains(&a) {
                addrs.push(a);
            }
        }
        addrs
    }

    /// Connect, or say exactly why not (Pathfinder closed on the Mac, Mac
    /// asleep or away) and keep retrying in the background, so the phone
    /// connects on its own as soon as the Mac is back.
    async fn client(&self, app: &AppHandle, node: &Node) -> Result<Arc<RemoteClient>> {
        if let Some(c) = self.current().await {
            return Ok(c);
        }
        let (id, name) = mac(node)
            .await?
            .context("this phone isn't paired with a Mac yet")?;
        status(app, "connecting", Some(&name), None);
        match self.attempt(app, node, &id, &name).await {
            Ok(c) => return Ok(c),
            Err(e) if e.to_string().contains("pair again") => return Err(e),
            Err(_) => {}
        }
        let result = self.diagnose(app, node, &id, &name).await;
        if result.is_err() {
            spawn_retry(app.clone());
        }
        result
    }

    /// One quick attempt. On success the connection is kept and shared.
    async fn attempt(
        &self,
        app: &AppHandle,
        node: &Node,
        id: &str,
        name: &str,
    ) -> Result<Arc<RemoteClient>> {
        let mut slot = self.client.lock().await;
        if let Some(c) = slot.as_ref().filter(|c| !c.is_closed()) {
            return Ok(c.clone());
        }
        let client =
            Arc::new(RemoteClient::connect_within(node, id, QUICK, on_event(app, name)).await?);
        // The first call proves the Mac still trusts this phone.
        match client.call("wake_info", json!({})).await {
            // Remember how to find and wake this Mac next time.
            Ok(info) => {
                let _ = std::fs::write(&self.wake_file, serde_json::to_vec(&info)?);
            }
            Err(_) if client.was_refused() => {
                drop(slot);
                return Err(self.forget_mac(app, node, id, name).await);
            }
            Err(e) => return Err(e),
        }
        *slot = Some(client.clone());
        drop(slot);
        status(app, "connected", Some(name), None);
        Ok(client)
    }

    /// The Mac removed this phone (or was reinstalled with a new identity):
    /// stop trying it and go back to pairing.
    async fn forget_mac(
        &self,
        app: &AppHandle,
        node: &Node,
        id: &str,
        name: &str,
    ) -> anyhow::Error {
        let _ = node.revoke(id).await;
        let _ = std::fs::remove_file(&self.wake_file);
        status(app, "unpaired", Some(name), None);
        anyhow!("this phone was removed from {name}; pair again")
    }

    /// Why the Mac didn't answer. If it seems asleep, try to wake it.
    async fn diagnose(
        &self,
        app: &AppHandle,
        node: &Node,
        id: &str,
        name: &str,
    ) -> Result<Arc<RemoteClient>> {
        let addrs = self.mac_addrs(node, id).await;
        if wake::probe(&addrs).await == Reach::AppClosed {
            status(app, "app_closed", Some(name), None);
            return Err(anyhow!("Pathfinder isn't open on {name}"));
        }
        if let Some(targets) = self.wake_targets() {
            status(app, "waking", Some(name), None);
            let until = std::time::Instant::now() + PATIENCE;
            while std::time::Instant::now() < until {
                let _ = wake::send_wake(&targets).await;
                match self.attempt(app, node, id, name).await {
                    Ok(c) => return Ok(c),
                    Err(e) if e.to_string().contains("pair again") => return Err(e),
                    Err(_) => {}
                }
                // Awake now, but Pathfinder isn't running.
                if wake::probe(&addrs).await == Reach::AppClosed {
                    status(app, "app_closed", Some(name), None);
                    return Err(anyhow!("Pathfinder isn't open on {name}"));
                }
            }
        }
        status(app, "offline", Some(name), None);
        Err(anyhow!("can't reach {name}"))
    }
}

/// Session events go to the UI; a dropped link starts the background retry.
fn on_event(app: &AppHandle, name: &str) -> impl Fn(Value) + Send + Sync + 'static {
    let (app, name) = (app.clone(), name.to_string());
    move |event: Value| {
        if event["type"] == "disconnected" {
            status(&app, "connecting", Some(&name), None);
            spawn_retry(app.clone());
        } else if event["type"] == "microbrowser" {
            // A web test running on the Mac, for the microbrowser screen.
            let _ = app.emit("microbrowser", &event["event"]);
        } else if event["type"] == "resync" {
            // Events were dropped; the UI reloads what it shows.
            let _ = app.emit("phone-resync", ());
        } else {
            let _ = app.emit("session", event);
        }
    }
}

/// Keep looking for the Mac until connected (one loop at a time), keeping the
/// banner accurate: Pathfinder closed vs. Mac unreachable.
fn spawn_retry(app: AppHandle) {
    if app.state::<Phone>().retrying.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(RETRY_EVERY).await;
            let phone = app.state::<Phone>();
            if phone.current().await.is_some() {
                break;
            }
            let Some(node) = app.state::<AppState>().sync.get().cloned() else {
                continue;
            };
            let Ok(Some((id, name))) = mac(&node).await else {
                break;
            };
            match phone.attempt(&app, &node, &id, &name).await {
                Ok(_) => break,
                // Removed on the Mac: pairing again is the only way back.
                Err(e) if e.to_string().contains("pair again") => break,
                Err(_) => {}
            }
            let addrs = phone.mac_addrs(&node, &id).await;
            if wake::probe(&addrs).await == Reach::AppClosed {
                status(&app, "app_closed", Some(&name), None);
            } else {
                if let Some(targets) = phone.wake_targets() {
                    let _ = wake::send_wake(&targets).await;
                }
                status(&app, "offline", Some(&name), None);
            }
        }
        app.state::<Phone>().retrying.store(false, Ordering::SeqCst);
    });
}

#[tauri::command]
pub async fn session(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    phone: tauri::State<'_, Phone>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    run(&app, &state.sync, &phone, &name, args)
        .await
        .map_err(|e| format!("{e:#}"))
}

async fn run(
    app: &AppHandle,
    slot: &Arc<OnceLock<Arc<Node>>>,
    phone: &Phone,
    name: &str,
    args: Value,
) -> Result<Value> {
    let node = node(slot).await?;
    match name {
        "phone_status" => {
            let mac = mac(&node).await?;
            let connected = phone
                .client
                .lock()
                .await
                .as_ref()
                .is_some_and(|c| !c.is_closed());
            Ok(json!({
                "paired": mac.is_some(),
                "mac": mac.map(|(id, name)| json!({"id": id, "name": name})),
                "connected": connected,
            }))
        }
        "pair" => {
            let code = args["code"].as_str().context("missing pairing code")?;
            let invite = Invite::decode(code).map_err(|_| anyhow!("That isn't a Pathfinder pairing code. Scan the code in Pathfinder → Settings → Phone on your Mac."))?;
            node.join(&invite).await.map_err(|e| {
                let text = format!("{e:#}");
                if text.contains("already used") || text.contains("expired") {
                    anyhow!("That code was already used or has expired. On your Mac, click Pair a phone again for a new one.")
                } else if text.contains("timed out") || text.contains("reach") {
                    anyhow!("Couldn't reach your Mac. Make sure Pathfinder is open there and still showing the code, then try again.")
                } else {
                    anyhow!("Pairing didn't work: {text}")
                }
            })?;
            phone.client(app, &node).await?;
            Ok(json!({}))
        }
        "link" => Ok(phone.link.lock().unwrap_or_else(|e| e.into_inner()).clone()),
        "connect" => {
            phone.client(app, &node).await?;
            Ok(json!({}))
        }
        _ => {
            let client = phone.client(app, &node).await?;
            match client.call(name, args.clone()).await {
                // The link dropped (Mac slept, network changed): reconnect once.
                Err(_) if client.is_closed() => {
                    phone.client(app, &node).await?.call(name, args).await
                }
                other => other,
            }
        }
    }
}
