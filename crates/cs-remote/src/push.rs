//! Web push to the phone web app, so it can show a notification while it's
//! closed: the Mac sends each `notify` event (unless the person is at the
//! Mac) to the push service of every paired web app that subscribed, end-to-
//! end encrypted for that browser (RFC 8291) and signed with this Mac's VAPID
//! key (RFC 8292).
//!
//! A subscription belongs to the paired device that sent it over the session
//! link, and is used only while that device is still trusted. Pushes go only
//! to the browsers' push services (https, known hosts), so a paired device
//! can't make the Mac send requests anywhere else.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cs_session::SessionEvent;
use cs_sync::Trust;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};
use web_push_native::{Auth, WebPushBuilder, p256};

/// Identifies this sender to push services (they may contact it about abuse).
const CONTACT: &str = "https://github.com/ashishc/pathfinder";
/// Push services of the browsers a phone runs: Chrome, Safari, Firefox, Edge.
const PUSH_HOSTS: &[&str] = &[
    "fcm.googleapis.com",
    "web.push.apple.com",
    "updates.push.services.mozilla.com",
    "notify.windows.com",
];
/// A notification is worth delivering for this long.
const TTL: Duration = Duration::from_secs(60 * 60);
/// A card from CSPA waits for its answer, so a phone that was off still gets it.
const CARD_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// What a phone gets for a `notify` event the person should get away from the Mac.
fn payload(event: SessionEvent) -> Option<Value> {
    let SessionEvent::Notify { id, title, body, reason, at_mac: false, card } = event else {
        return None;
    };
    let mut p = json!({"title": title, "body": body, "id": id, "reason": reason});
    if let Some(card) = card {
        p["card"] = card.into();
    }
    Some(p)
}

pub struct Push {
    key: ES256KeyPair,
    file: PathBuf,
    /// Device id → its subscription (`PushSubscription.toJSON()`).
    subs: Mutex<HashMap<String, Value>>,
    http: reqwest::Client,
}

impl std::fmt::Debug for Push {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Push").finish_non_exhaustive()
    }
}

/// A push service address: https, on a known push service.
fn allowed(endpoint: &str) -> Result<()> {
    let url = reqwest::Url::parse(endpoint).context("not a push address")?;
    let host = url.host_str().unwrap_or_default();
    let known = PUSH_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")));
    if url.scheme() != "https" || !known {
        bail!("{host} isn't a browser push service");
    }
    Ok(())
}

/// The browser's keys and address from a subscription, checked.
fn builder(sub: &Value) -> Result<WebPushBuilder> {
    let endpoint = sub["endpoint"].as_str().context("no push address")?;
    allowed(endpoint)?;
    let decode = |key: &str| {
        URL_SAFE_NO_PAD
            .decode(
                sub["keys"][key]
                    .as_str()
                    .unwrap_or_default()
                    .trim_end_matches('='),
            )
            .with_context(|| format!("bad `{key}`"))
    };
    let auth = decode("auth")?;
    if auth.len() != 16 {
        bail!("bad `auth`");
    }
    let public = p256::PublicKey::from_sec1_bytes(&decode("p256dh")?).context("bad `p256dh`")?;
    Ok(
        WebPushBuilder::new(endpoint.parse()?, public, Auth::clone_from_slice(&auth))
            .with_valid_duration(TTL),
    )
}

impl Push {
    /// The VAPID key is kept in `dir` (made on first use), with the subscriptions.
    pub fn open(dir: &Path) -> Result<Arc<Self>> {
        std::fs::create_dir_all(dir)?;
        let key_file = dir.join("vapid.key");
        let key = match std::fs::read(&key_file) {
            Ok(bytes) => ES256KeyPair::from_bytes(&bytes).map_err(|e| anyhow::anyhow!("{e}"))?,
            Err(_) => {
                let key = ES256KeyPair::generate();
                write_private(&key_file, &key.to_bytes())?;
                key
            }
        };
        let file = dir.join("subscriptions.json");
        let subs = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Arc::new(Self {
            key,
            file,
            subs: Mutex::new(subs),
            http,
        }))
    }

    /// What the browser subscribes with (`applicationServerKey`), base64url.
    pub fn public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.public_key().public_key().to_bytes_uncompressed())
    }

    /// `peer` (a paired device) wants pushes at `sub`; replaces its earlier one.
    pub fn subscribe(&self, peer: &str, sub: Value) -> Result<()> {
        builder(&sub)?;
        let mut subs = self.subs.lock().unwrap_or_else(|e| e.into_inner());
        subs.insert(peer.to_string(), sub);
        self.save(&subs)
    }

    pub fn unsubscribe(&self, peer: &str) -> Result<()> {
        let mut subs = self.subs.lock().unwrap_or_else(|e| e.into_inner());
        if subs.remove(peer).is_some() {
            self.save(&subs)?;
        }
        Ok(())
    }

    fn save(&self, subs: &HashMap<String, Value>) -> Result<()> {
        write_private(&self.file, &serde_json::to_vec(subs)?)
    }

    /// Send `payload` to every subscribed device that is still trusted.
    /// Subscriptions the push service says are gone, or of devices no longer
    /// trusted, are dropped.
    pub async fn send(&self, trust: &Trust, payload: &Value) {
        let subs: Vec<(String, Value)> = self
            .subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .into_iter()
            .collect();
        let body = payload.to_string();
        let ttl = if payload["card"].is_string() { CARD_TTL } else { TTL };
        for (peer, sub) in subs {
            if !trust.is_trusted(&peer).unwrap_or(false) {
                let _ = self.unsubscribe(&peer);
                continue;
            }
            let gone = match self.deliver(&sub, &body, ttl).await {
                Ok(status) => status == 404 || status == 410,
                Err(_) => false,
            };
            if gone {
                let _ = self.unsubscribe(&peer);
            }
        }
    }

    /// One push; the push service's HTTP status.
    async fn deliver(&self, sub: &Value, body: &str, ttl: Duration) -> Result<u16> {
        let request = builder(sub)?
            .with_valid_duration(ttl)
            .with_vapid(&self.key, CONTACT)
            .build(body.as_bytes())
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let (parts, body) = request.into_parts();
        let mut req = self.http.post(parts.uri.to_string()).body(body);
        for (name, value) in &parts.headers {
            req = req.header(name.as_str(), value.as_bytes());
        }
        // Delivered promptly, as a chat app's message would be.
        req = req.header("Urgency", "high");
        Ok(req.send().await?.status().as_u16())
    }

    /// Push each `notify` event the person should get away from the Mac.
    pub fn spawn(self: &Arc<Self>, trust: Trust, mut events: broadcast::Receiver<SessionEvent>) {
        let push = self.clone();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => {
                        if let Some(payload) = payload(event) {
                            push.send(&trust, &payload).await;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }
}

/// Owner-only: the key signs pushes as this Mac.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(endpoint: &str) -> Value {
        // A browser's subscription keys (any valid P-256 point and 16 bytes).
        let ua = ES256KeyPair::generate();
        json!({
            "endpoint": endpoint,
            "expirationTime": 1_800_000_000_000u64,
            "keys": {
                "p256dh": URL_SAFE_NO_PAD.encode(ua.public_key().public_key().to_bytes_uncompressed()),
                "auth": URL_SAFE_NO_PAD.encode([7u8; 16]),
            }
        })
    }

    #[test]
    fn phones_get_what_the_person_should_see_away_from_the_mac() {
        let note = |at_mac, card: Option<&str>| SessionEvent::Notify {
            id: String::new(),
            title: "Shop".into(),
            body: "Merge PR 12?".into(),
            reason: "assistant".into(),
            at_mac,
            card: card.map(String::from),
        };
        assert_eq!(payload(note(true, Some("d1"))), None);
        assert_eq!(payload(note(false, Some("d1"))).unwrap()["card"], "d1");
        assert!(payload(note(false, None)).unwrap().get("card").is_none());
    }

    #[test]
    fn only_browser_push_services_and_well_formed_keys() {
        let dir = tempfile::tempdir().unwrap();
        let push = Push::open(dir.path()).unwrap();
        assert!(
            push.subscribe("p", sub("https://fcm.googleapis.com/fcm/send/abc"))
                .is_ok()
        );
        assert!(
            push.subscribe("p", sub("https://web.push.apple.com/QE"))
                .is_ok()
        );
        assert!(
            push.subscribe("p", sub("https://wns2-by3p.notify.windows.com/w/?token=x"))
                .is_ok()
        );
        assert!(
            push.subscribe("p", sub("http://fcm.googleapis.com/x"))
                .is_err(),
            "https only"
        );
        assert!(
            push.subscribe("p", sub("https://192.168.1.10/x")).is_err(),
            "not a push service"
        );
        assert!(
            push.subscribe("p", sub("https://fcm.googleapis.com.evil.test/x"))
                .is_err()
        );
        let mut bad = sub("https://fcm.googleapis.com/x");
        bad["keys"]["auth"] = json!(URL_SAFE_NO_PAD.encode([1u8; 5]));
        assert!(
            push.subscribe("p", bad).is_err(),
            "a short auth is refused, not a panic"
        );

        // Signed and encrypted for that browser.
        let req = builder(&sub("https://fcm.googleapis.com/fcm/send/abc"))
            .unwrap()
            .with_vapid(&push.key, CONTACT)
            .build(b"{}".to_vec())
            .unwrap();
        assert!(
            req.headers()["authorization"]
                .to_str()
                .unwrap()
                .starts_with("vapid t=")
        );
        assert_eq!(req.headers()["content-encoding"], "aes128gcm");

        // The key and subscriptions survive a restart; the key file is private.
        let key = push.public_key();
        let again = Push::open(dir.path()).unwrap();
        assert_eq!(again.public_key(), key);
        assert!(again.subs.lock().unwrap().contains_key("p"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("vapid.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
