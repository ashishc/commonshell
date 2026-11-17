//! The phone app: no agents run here. Session commands from the UI go to the
//! paired Mac over the peer-to-peer link (`pf_remote`), and its chat events
//! come back as the same `session` events the desktop window gets. Connecting
//! wakes the Mac when it sleeps and the phone is on its network, tells the UI
//! when Commonshell simply isn't open on the Mac, and keeps retrying until the
//! Mac is back. A phone can be paired with several Macs; it talks to one at a
//! time, the one picked in the app (the most recently paired by default).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    /// Where each Mac's wake details (learned on connect) and the picked Mac are kept.
    dir: PathBuf,
    /// The Mac picked in the app, if any.
    selected: std::sync::Mutex<Option<String>>,
    /// A background retry loop is running.
    retrying: AtomicBool,
    /// Bumped by each connection attempt, so the end of an older connection
    /// isn't taken for the end of the current one.
    generation: AtomicU64,
    /// The app is on screen (the UI reports it); notifications show only when it isn't.
    visible: AtomicBool,
}

pub fn init(app: &tauri::App) -> Result<()> {
    let dir = pf_core::config::data_dir()?;
    let selected = std::fs::read_to_string(dir.join(SELECTED_FILE))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    app.manage(Phone {
        client: Mutex::new(None),
        link: std::sync::Mutex::new(json!({"state": "connecting", "mac": null, "error": null})),
        dir,
        selected: std::sync::Mutex::new(selected),
        retrying: AtomicBool::new(false),
        generation: AtomicU64::new(0),
        visible: AtomicBool::new(true),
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

const SELECTED_FILE: &str = "phone-mac";
/// Where the only Mac's wake details were kept before several Macs.
const LEGACY_WAKE_FILE: &str = "mac-wake.json";

/// Paired Macs, most recently paired first.
async fn macs(node: &Node) -> Result<Vec<(String, String)>> {
    let mut paired = node.paired().await?;
    paired.sort_by(|a, b| b.added_at.cmp(&a.added_at));
    Ok(paired.into_iter().map(|d| (d.id, d.name)).collect())
}

fn status(app: &AppHandle, state: &str, mac_name: Option<&str>, error: Option<&str>) {
    let mut state = state;
    if let Some(phone) = app.try_state::<Phone>() {
        // A retry or diagnosis that started before the link came back can
        // finish after it: never report the Mac missing over a live link.
        // (If an attempt holds the lock, it reports its own result after.)
        let live = phone
            .client
            .try_lock()
            .is_ok_and(|slot| slot.as_ref().is_some_and(|c| !c.is_closed()));
        if live && matches!(state, "connecting" | "waking" | "offline" | "app_closed") {
            state = "connected";
        }
    }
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
/// How long a connection that survived the background gets to answer.
const HEALTH: Duration = Duration::from_secs(5);

impl Phone {
    /// The Mac to talk to: the one picked in the app, else the most recently paired.
    async fn mac(&self, node: &Node) -> Result<Option<(String, String)>> {
        let all = macs(node).await?;
        let picked = self.picked();
        Ok(all
            .iter()
            .find(|(id, _)| Some(id) == picked.as_ref())
            .or(all.first())
            .cloned())
    }

    fn picked(&self) -> Option<String> {
        self.selected
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn pick(&self, id: Option<&str>) {
        *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = id.map(str::to_string);
        let file = self.dir.join(SELECTED_FILE);
        let _ = match id {
            Some(id) => std::fs::write(file, id),
            None => std::fs::remove_file(file),
        };
    }

    fn wake_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("mac-wake-{id}.json"))
    }

    /// Remember how to find and wake this Mac next time.
    fn remember(&self, id: &str, info: &Value) {
        if let Ok(bytes) = serde_json::to_vec(info) {
            let _ = std::fs::write(self.wake_file(id), bytes);
        }
    }

    fn any_wake_file(&self) -> bool {
        std::fs::read_dir(&self.dir).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("mac-wake-") && name.ends_with(".json")
            })
        })
    }

    /// Drop the connection (another Mac was picked).
    async fn disconnect(&self) {
        if let Some(c) = self.client.lock().await.take() {
            c.close();
        }
    }

    /// The live connection, if any.
    async fn current(&self) -> Option<Arc<RemoteClient>> {
        self.client
            .lock()
            .await
            .as_ref()
            .filter(|c| !c.is_closed())
            .cloned()
    }

    /// What a Mac said about itself last time: `{"targets": [...], "addrs": [...]}`.
    fn mac_info(&self, id: &str) -> Value {
        // Before several Macs, there was one file for the only Mac; it is
        // used only until any Mac has its own file (see `remember`).
        let saved: Value = std::fs::read(self.wake_file(id))
            .or_else(|e| {
                if self.any_wake_file() {
                    return Err(e);
                }
                std::fs::read(self.dir.join(LEGACY_WAKE_FILE))
            })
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

    fn wake_targets(&self, id: &str) -> Option<Value> {
        let t = self.mac_info(id)["targets"].clone();
        t.as_array().is_some_and(|a| !a.is_empty()).then_some(t)
    }

    /// Where to look for the Mac: the addresses it reported last time (current
    /// even after its IP changed) and the ones from pairing.
    async fn mac_addrs(&self, node: &Node, id: &str) -> Vec<std::net::SocketAddr> {
        let mut addrs: Vec<std::net::SocketAddr> = self.mac_info(id)["addrs"]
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

    /// Connect, or say exactly why not (Commonshell closed on the Mac, Mac
    /// asleep or away) and keep retrying in the background, so the phone
    /// connects on its own as soon as the Mac is back.
    async fn client(&self, app: &AppHandle, node: &Node) -> Result<Arc<RemoteClient>> {
        if let Some(c) = self.current().await {
            return Ok(c);
        }
        let (id, name) = self
            .mac(node)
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
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let events = on_event(app, id, name, generation);
        let client = Arc::new(RemoteClient::connect_within(node, id, QUICK, events).await?);
        // The first call proves the Mac still trusts this phone.
        match client.call("wake_info", json!({})).await {
            Ok(info) => self.remember(id, &info),
            Err(_) if client.was_refused() => {
                drop(slot);
                return Err(self.forget_mac(app, node, id, name).await);
            }
            Err(e) => return Err(e),
        }
        match self.mac(node).await {
            Ok(Some((m, _))) if m == id => {}
            // Another Mac was picked meanwhile (or the list can't be read):
            // don't keep a connection nothing tracks.
            other => {
                client.close();
                other?;
                return Err(anyhow!("another Mac was picked"));
            }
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
        let _ = std::fs::remove_file(self.wake_file(id));
        if self.picked().as_deref() == Some(id) {
            self.pick(None);
        }
        status(app, "unpaired", Some(name), None);
        anyhow!("this phone was removed from {name}; pair again")
    }

    /// The app is back from the background. A connection that went quiet
    /// while the phone slept (Wi-Fi dropped, the network changed) can still
    /// look open, and calls on it would wait out their full timeout: check it
    /// answers quickly, else drop it and connect again.
    async fn resume(&self, app: &AppHandle, node: &Node) -> Result<Arc<RemoteClient>> {
        if let Some(c) = self.current().await {
            match c.call_within("wake_info", json!({}), HEALTH).await {
                Ok(info) => {
                    if let Some((id, _)) = self.mac(node).await? {
                        self.remember(&id, &info);
                    }
                    return Ok(c);
                }
                Err(_) => {
                    let mut slot = self.client.lock().await;
                    if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &c)) {
                        slot.take();
                    }
                    drop(slot);
                    c.close();
                }
            }
        }
        self.client(app, node).await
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
            return Err(anyhow!("Commonshell isn't open on {name}"));
        }
        if let Some(targets) = self.wake_targets(id) {
            status(app, "waking", Some(name), None);
            let until = std::time::Instant::now() + PATIENCE;
            while std::time::Instant::now() < until {
                let _ = wake::send_wake(&targets).await;
                match self.attempt(app, node, id, name).await {
                    Ok(c) => return Ok(c),
                    Err(e) if e.to_string().contains("pair again") => return Err(e),
                    Err(_) => {}
                }
                // Awake now, but Commonshell isn't running.
                if wake::probe(&addrs).await == Reach::AppClosed {
                    status(app, "app_closed", Some(name), None);
                    return Err(anyhow!("Commonshell isn't open on {name}"));
                }
            }
        }
        status(app, "offline", Some(name), None);
        Err(anyhow!("can't reach {name}"))
    }
}

/// Session events go to the UI; a dropped link starts the background retry.
/// Events from a Mac that is no longer the picked one, or from a connection
/// that has since been replaced, are dropped.
fn on_event(
    app: &AppHandle,
    id: &str,
    name: &str,
    generation: u64,
) -> impl Fn(Value) + Send + Sync + 'static {
    let (app, id, name) = (app.clone(), id.to_string(), name.to_string());
    move |event: Value| {
        let phone = app.state::<Phone>();
        if phone.picked().is_some_and(|p| p != id)
            || phone.generation.load(Ordering::SeqCst) != generation
        {
            return;
        }
        if event["type"] == "disconnected" {
            status(&app, "connecting", Some(&name), None);
            spawn_retry(app.clone());
        } else if event["type"] == "microbrowser" {
            // A web test running on the Mac, for the microbrowser screen.
            let _ = app.emit("microbrowser", &event["event"]);
        } else if event["type"] == "notify" {
            // From the picked Mac only (checked above), so it is this person's.
            // Shown unless they're looking at the app or sitting at the Mac.
            if !phone.visible.load(Ordering::SeqCst) && event["at_mac"] != true {
                use tauri_plugin_notification::NotificationExt;
                let _ = app
                    .notification()
                    .builder()
                    .title(event["title"].as_str().unwrap_or("Commonshell"))
                    .body(event["body"].as_str().unwrap_or_default())
                    .show();
            }
            let _ = app.emit("session", event);
        } else if event["type"] == "resync" {
            // Events were dropped; the UI reloads what it shows.
            let _ = app.emit("phone-resync", ());
        } else {
            let _ = app.emit("session", event);
        }
    }
}

/// Keep looking for the Mac until connected (one loop at a time), keeping the
/// banner accurate: Commonshell closed vs. Mac unreachable.
fn spawn_retry(app: AppHandle) {
    if app.state::<Phone>().retrying.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(RETRY_EVERY).await;
            let phone = app.state::<Phone>();
            if phone.current().await.is_some() {
                // Connected elsewhere meanwhile; make sure the UI knows.
                let mac = phone.link.lock().unwrap_or_else(|e| e.into_inner())["mac"]
                    .as_str()
                    .map(str::to_string);
                status(&app, "connected", mac.as_deref(), None);
                break;
            }
            let Some(node) = app.state::<AppState>().sync.get().cloned() else {
                continue;
            };
            let Ok(Some((id, name))) = phone.mac(&node).await else {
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
                if let Some(targets) = phone.wake_targets(&id) {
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
            let mac = phone.mac(&node).await?;
            let all = macs(&node).await?;
            let connected = phone
                .client
                .lock()
                .await
                .as_ref()
                .is_some_and(|c| !c.is_closed());
            Ok(json!({
                "paired": mac.is_some(),
                "mac": mac.map(|(id, name)| json!({"id": id, "name": name})),
                "macs": all.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
                "connected": connected,
            }))
        }
        "pair" => {
            let code = args["code"].as_str().context("missing pairing code")?;
            let invite = Invite::decode(code).map_err(|_| anyhow!("That isn't a Commonshell pairing code. Scan the code in Commonshell → Settings → Phone on your Mac."))?;
            node.join(&invite).await.map_err(|e| {
                let text = format!("{e:#}");
                if text.contains("already used") || text.contains("expired") {
                    anyhow!("That code was already used or has expired. On your Mac, click Pair a phone again for a new one.")
                } else if text.contains("timed out") || text.contains("reach") {
                    anyhow!("Couldn't reach your Mac. Make sure Commonshell is open there and still showing the code, then try again.")
                } else {
                    anyhow!("Pairing didn't work: {text}")
                }
            })?;
            // Talk to the Mac just paired: the one the code came from.
            phone.pick(Some(&invite.addr.id.to_string()));
            phone.disconnect().await;
            phone.client(app, &node).await?;
            Ok(json!({}))
        }
        "select_mac" => {
            let id = args["id"].as_str().context("missing `id`")?;
            let (_, name) = macs(&node)
                .await?
                .into_iter()
                .find(|(m, _)| m == id)
                .context("that Mac isn't paired with this phone")?;
            phone.pick(Some(id));
            phone.disconnect().await;
            status(app, "connecting", Some(&name), None);
            Ok(json!({}))
        }
        "link" => Ok(phone.link.lock().unwrap_or_else(|e| e.into_inner()).clone()),
        "connect" => {
            phone.client(app, &node).await?;
            Ok(json!({}))
        }
        "visible" => {
            phone
                .visible
                .store(args["on"].as_bool().unwrap_or(true), Ordering::SeqCst);
            Ok(json!({}))
        }
        "resume" => {
            phone.resume(app, &node).await?;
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
