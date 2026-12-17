//! Peer-to-peer sync between one person's devices over iroh: QUIC connections
//! authenticated by each device's key, with hole punching and an encrypted
//! relay fallback. No server stores or can read the data.
//!
//! Pairing: one device shows an invite (a QR code or text) holding its address
//! and a one-time token. The other device dials that address, which pins the
//! inviter's key, and presents the token. Both then add each other to the
//! device registry in the replicated document; every device trusts the
//! devices in that registry that have not been revoked.
//!
//! Sync: a device dials a trusted peer and both run the Automerge sync
//! protocol (see `cs_core::replica`) until neither has changes the other lacks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use iroh::protocol::{AcceptError, ProtocolHandler, Router, RouterBuilder};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey};
use cs_core::config::SyncConfig;
use cs_core::replica::{ImportStats, Replica, SyncState};
use cs_core::store::Store;
use rand::RngExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

pub mod api;

pub const ALPN_SYNC: &[u8] = b"commonshell/sync/1";
pub const ALPN_PAIR: &[u8] = b"commonshell/pair/1";
const INVITE_PREFIX: &str = "cs1.";
const INVITE_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_FRAME: usize = 64 << 20;
const MAX_ROUNDS: usize = 200;
/// How long an incoming session waits for the local store. Two devices that
/// dial each other at the same moment each hold their own store; this breaks
/// the deadlock and the next round of syncing succeeds.
const LOCK_WAIT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const SESSION_TIMEOUT: Duration = Duration::from_secs(120);

pub type SharedStore = Arc<Mutex<Store>>;

/// Accept `alpn` and, with the same handler, its name from before the rename
/// (see [`cs_core::legacy::old_alpn`]), so devices on older versions still
/// connect. The new name is preferred when the other side offers both.
pub fn accept_compat(router: RouterBuilder, alpn: &[u8], handler: impl ProtocolHandler) -> RouterBuilder {
    let handler = Arc::new(handler);
    let router = router.accept(alpn, handler.clone());
    match cs_core::legacy::old_alpn(alpn) {
        Some(old) => router.accept(old, handler),
        None => router,
    }
}

/// Connect to `addr` on `alpn`, offering its name from before the rename
/// too, so a device on an older version still answers.
pub async fn connect_compat(endpoint: &Endpoint, addr: impl Into<EndpointAddr>, alpn: &[u8]) -> Result<Connection> {
    let opts = iroh::endpoint::ConnectOptions::new()
        .with_additional_alpns(cs_core::legacy::old_alpn(alpn).map(<[u8]>::to_vec).into_iter().collect());
    Ok(endpoint.connect_with_opts(addr, alpn, opts).await?.await?)
}

/// The relay map for `relay_urls` (https, or plain http on this computer for
/// `iroh-relay --dev`), with the access token. `None` when none are set.
pub fn own_relays(cfg: &SyncConfig) -> Result<Option<iroh::RelayMap>> {
    if cfg.relay_urls.is_empty() {
        return Ok(None);
    }
    let mut urls = vec![];
    for raw in &cfg.relay_urls {
        let url: iroh::RelayUrl = raw.trim().parse().with_context(|| format!("sync.relay_urls: {raw:?} is not a URL"))?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if url.scheme() != "https" && !(url.scheme() == "http" && local) {
            bail!("sync.relay_urls: {raw} must use https:// (plain http only for a relay on this computer)");
        }
        urls.push(url);
    }
    let map = iroh::RelayMap::from_iter(urls);
    Ok(Some(match cfg.relay_token() {
        Some(t) => map.with_auth_token(t),
        None => map,
    }))
}

/// Connect to the relays in `cfg` (`cs relay check`) and say which one this
/// device would use, or why none works.
pub async fn check_relay(cfg: &SyncConfig) -> Result<String> {
    let map = own_relays(cfg)?.context("no own relay set (sync.relay_urls); n0's public relays are in use")?;
    let mut b = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(map));
    if let Some(r) = relay_roots(cfg)? {
        b = b.ca_tls_config(iroh::tls::CaTlsConfig::embedded().with_extra_roots(r));
    }
    let endpoint = b.bind().await.context("starting a test endpoint")?;
    let online = tokio::time::timeout(Duration::from_secs(15), endpoint.online()).await;
    let home = endpoint.addr().relay_urls().next().map(|u| u.to_string());
    endpoint.close().await;
    match (online, home) {
        (Ok(()), Some(url)) => Ok(url),
        _ => bail!(
            "couldn't connect to {} in 15 s: check the URL, that the server is up and reachable (TCP 443), \
             the token (if the relay asks for one) and its certificate (relay_ca_file for a private CA)",
            cfg.relay_urls.join(", ")
        ),
    }
}

/// Extra CA certificates to trust for the relay (`relay_ca_file`, PEM).
fn relay_roots(cfg: &SyncConfig) -> Result<Option<Vec<rustls_pki_types::CertificateDer<'static>>>> {
    use rustls_pki_types::pem::PemObject;
    let Some(path) = &cfg.relay_ca_file else { return Ok(None) };
    let certs = rustls_pki_types::CertificateDer::pem_file_iter(path)
        .with_context(|| format!("sync.relay_ca_file: reading {}", path.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("sync.relay_ca_file: {} is not PEM certificates", path.display()))?;
    if certs.is_empty() {
        bail!("sync.relay_ca_file: no certificates in {}", path.display());
    }
    Ok(Some(certs))
}

/// What one device shows another to pair with it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Invite {
    pub addr: EndpointAddr,
    pub token: String,
    pub name: String,
    /// The access token of the Mac's own relay (its URL is in `addr`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_token: Option<String>,
}

impl Invite {
    pub fn encode(&self) -> String {
        format!(
            "{INVITE_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).expect("invite serializes"))
        )
    }

    /// The code itself, or a link to the phone web app with it after `#pair=`.
    pub fn decode(code: &str) -> Result<Self> {
        let code = code.trim();
        let body = code
            .rsplit_once("#pair=")
            .map_or(code, |(_, c)| c);
        // Or a code from before the rename, with the old prefix.
        let body = body
            .strip_prefix(INVITE_PREFIX)
            .or_else(|| body.strip_prefix(cs_core::legacy::INVITE_PREFIX))
            .context("not a pairing code")?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .context("pairing code is damaged")?;
        serde_json::from_slice(&bytes).context("pairing code is damaged")
    }

    /// A link to the phone web app at `web` that pairs with this invite:
    /// any phone camera opens it straight into the web app.
    pub fn link(&self, web: &str) -> String {
        format!("{}/#pair={}", web.trim().trim_end_matches('/'), self.encode())
    }

    /// The QR code of [`Invite::link`].
    pub fn link_qr_svg(&self, web: &str) -> Result<String> {
        let code = qrcode::QrCode::new(self.link(web))?;
        Ok(code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(240, 240)
            .quiet_zone(true)
            .build())
    }

    pub fn qr_svg(&self) -> Result<String> {
        let code = qrcode::QrCode::new(self.encode())?;
        Ok(code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(240, 240)
            .quiet_zone(true)
            .build())
    }

    /// The QR code drawn with half-block characters, for a terminal.
    pub fn qr_text(&self) -> Result<String> {
        let code = qrcode::QrCode::new(self.encode())?;
        Ok(code
            .render::<qrcode::render::unicode::Dense1x2>()
            .quiet_zone(true)
            .build())
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SyncReport {
    pub peer: String,
    pub rounds: usize,
    pub stats: ImportStats,
}

/// A device as the UI shows it: registry entry plus local sync history.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub this_device: bool,
    pub added_at: String,
    pub revoked_at: Option<String>,
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PairRequest {
    token: String,
    name: String,
    /// A device that only continues sessions and has no store to sync (the
    /// phone web app): paired and trusted, but never synced with.
    #[serde(default)]
    session_only: bool,
}

#[derive(Serialize, Deserialize)]
struct PairReply {
    ok: bool,
    name: String,
    error: Option<String>,
}

struct Inner {
    store: SharedStore,
    replica_path: PathBuf,
    id: String,
    name: String,
    /// Open invites: token, when it expires, and the device that used it.
    invites: std::sync::Mutex<Vec<(String, Instant, Option<String>)>>,
    /// Own relay in use: its access token goes in pairing codes, so phones
    /// and browsers can use the relay too.
    relay_token: Option<String>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inner")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Inner {
    /// Devices paired as session only (see `PairRequest::session_only`).
    fn session_only_path(&self) -> PathBuf {
        self.replica_path.with_file_name("session-only.json")
    }

    /// Agents paired with this device (see [`Trust::pair_agent`]): local, not replicated.
    fn agents_path(&self) -> PathBuf {
        self.replica_path.with_file_name("agents.json")
    }

    fn session_only(&self) -> Vec<String> {
        std::fs::read(self.session_only_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn mark_session_only(&self, peer: &str) -> Result<()> {
        let mut ids = self.session_only();
        if !ids.iter().any(|i| i == peer) {
            ids.push(peer.to_string());
        }
        std::fs::write(self.session_only_path(), serde_json::to_vec(&ids)?)?;
        Ok(())
    }

    /// A token pairs one device. That device may use it again until it
    /// expires (a phone retrying after a lost reply, or reopening the link);
    /// any other device is refused.
    fn take_token(&self, token: &str, peer: &str) -> bool {
        let mut invites = self.invites.lock().unwrap();
        invites.retain(|(_, expires, _)| *expires > Instant::now());
        match invites
            .iter_mut()
            .find(|(t, _, _)| constant_time_eq(t.as_bytes(), token.as_bytes()))
        {
            Some((_, _, used_by @ None)) => {
                *used_by = Some(peer.to_string());
                true
            }
            Some((_, _, Some(by))) => by == peer,
            None => false,
        }
    }

    /// Pairing failed after `take_token`: the code is still unused.
    fn give_back_token(&self, token: &str, peer: &str) {
        let mut invites = self.invites.lock().unwrap();
        if let Some((_, _, used_by)) = invites
            .iter_mut()
            .find(|(t, _, _)| constant_time_eq(t.as_bytes(), token.as_bytes()))
            && used_by.as_deref() == Some(peer)
        {
            *used_by = None;
        }
    }

    /// Record a newly paired device. Called with the store held, like every
    /// replica access, so it can't interleave with a sync session.
    async fn add_paired(
        &self,
        store: &mut Store,
        peer: &EndpointAddr,
        peer_name: &str,
    ) -> Result<()> {
        let (mut replica, _lock) = open_for_write(&self.replica_path).await?;
        replica.add_device(&self.id, &self.name, Utc::now())?;
        // A removed phone pairing again keeps its identity; the fresh code
        // is the person letting it back in.
        replica.readmit_device(&peer.id.to_string())?;
        replica.add_device(&peer.id.to_string(), peer_name, Utc::now())?;
        replica.save()?;
        store.save_sync_peer(&peer.id.to_string(), &serde_json::to_string(peer)?)
    }
}

pub struct Node {
    router: Router,
    inner: Arc<Inner>,
}

/// Answers "is this device paired with us?" for protocols other crates add
/// to the endpoint (see [`Node::start_with`]).
#[derive(Clone)]
pub struct Trust(Arc<Inner>);

impl std::fmt::Debug for Trust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Trust").field(&self.0.id).finish()
    }
}

impl Trust {
    /// Paired and not revoked. Reads the registry without waiting on a sync
    /// session that holds the store.
    pub fn is_trusted(&self, peer: &str) -> Result<bool> {
        if peer == self.0.id {
            return Ok(false);
        }
        Replica::open(&self.0.replica_path)?.is_trusted(peer)
    }

    /// Pair `peer` as an agent with a pairing code's `token` (the Mac's own
    /// agent protocol calls this, see `cs_remote::AgentServer`). Agents are
    /// kept apart from devices: never in the replicated registry, so
    /// [`Trust::is_trusted`] stays false for them and sync, sessions and
    /// teams refuse them. Returns this device's name.
    pub fn pair_agent(&self, token: &str, peer: &str, name: &str) -> Result<String> {
        if peer == self.0.id {
            bail!("that pairing code is from this device");
        }
        if self.is_trusted(peer)? {
            bail!("this key already belongs to a paired device; an agent needs its own");
        }
        if !self.0.take_token(token, peer) {
            bail!("the code was already used or has expired");
        }
        let added = (|| {
            let mut agents = self.agents();
            agents.retain(|a| a.id != peer);
            agents.push(AgentPeer {
                id: peer.to_string(),
                name: name.trim().chars().take(64).collect(),
                added_at: Utc::now().to_rfc3339(),
            });
            replace_private(&self.0.agents_path(), &serde_json::to_vec_pretty(&agents)?)
        })();
        if let Err(e) = added {
            self.0.give_back_token(token, peer);
            return Err(e);
        }
        Ok(self.0.name.clone())
    }

    /// Paired as an agent, and not removed since. Read from disk each time,
    /// so removing an agent from `agents.json` cuts it off at once.
    pub fn is_agent(&self, peer: &str) -> bool {
        self.agents().iter().any(|a| a.id == peer)
    }

    /// The agents paired with this device (`sync/agents.json`).
    pub fn agents(&self) -> Vec<AgentPeer> {
        std::fs::read(self.0.agents_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Stop trusting agent `peer`.
    pub fn remove_agent(&self, peer: &str) -> Result<()> {
        let mut agents = self.agents();
        agents.retain(|a| a.id != peer);
        replace_private(&self.0.agents_path(), &serde_json::to_vec_pretty(&agents)?)
    }
}

/// An AI agent paired with this device (see [`Trust::pair_agent`]).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentPeer {
    pub id: String,
    pub name: String,
    pub added_at: String,
}

/// [`write_private`], replacing what `path` had in one step.
fn replace_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    write_private(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

impl Node {
    /// Bind this device's endpoint and start answering pair and sync requests.
    pub async fn start(store: SharedStore, data_dir: &Path, cfg: &SyncConfig) -> Result<Self> {
        Self::start_with(store, data_dir, cfg, |router, _| router).await
    }

    /// Like [`Node::start`], and lets the caller accept more protocols on the
    /// same endpoint (same device key, same pairing).
    pub async fn start_with(
        store: SharedStore,
        data_dir: &Path,
        cfg: &SyncConfig,
        extra: impl FnOnce(RouterBuilder, Trust) -> RouterBuilder,
    ) -> Result<Self> {
        let dir = data_dir.join("sync");
        std::fs::create_dir_all(&dir)?;
        let key = load_or_create_key(&dir.join("device.key"))?;
        let own = own_relays(cfg)?;
        let roots = relay_roots(cfg)?;
        let builder = || {
            let b = match (&own, cfg.relay) {
                (_, false) => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
                // Your own relay: no n0 relay and no n0 address lookup.
                (Some(map), true) => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(map.clone())),
                (None, true) => Endpoint::builder(presets::N0),
            };
            let b = match &roots {
                Some(r) => b.ca_tls_config(iroh::tls::CaTlsConfig::embedded().with_extra_roots(r.clone())),
                None => b,
            };
            b.secret_key(key.clone())
        };
        // Keep the same port across restarts, so a peer that only knows this
        // device's direct address (relays off) can still reach it. If another
        // process has it, any port will do for now.
        let port_file = dir.join("port");
        let saved: Option<u16> = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|p| p.trim().parse().ok());
        let endpoint = match saved {
            Some(port) => match builder()
                .bind_addr(std::net::SocketAddr::from(([0, 0, 0, 0], port)))?
                .bind()
                .await
            {
                Ok(e) => e,
                Err(_) => builder().bind().await.context("starting sync endpoint")?,
            },
            None => {
                let e = builder().bind().await.context("starting sync endpoint")?;
                if let Some(a) = e.bound_sockets().iter().find(|a| a.is_ipv4()) {
                    std::fs::write(&port_file, a.port().to_string())?;
                }
                e
            }
        };
        let inner = Arc::new(Inner {
            store,
            replica_path: dir.join("replica.automerge"),
            id: endpoint.id().to_string(),
            name: cfg.device_name.clone().unwrap_or_else(default_device_name),
            invites: std::sync::Mutex::new(Vec::new()),
            relay_token: own.as_ref().and(cfg.relay_token()),
        });
        let router = Router::builder(endpoint);
        let router = accept_compat(router, ALPN_PAIR, PairHandler(inner.clone()));
        let router = accept_compat(router, ALPN_SYNC, SyncHandler(inner.clone()));
        let router = extra(router, Trust(inner.clone())).spawn();
        Ok(Self { router, inner })
    }

    pub fn trust(&self) -> Trust {
        Trust(self.inner.clone())
    }

    /// Paired devices other than this one that have not been revoked.
    pub async fn paired(&self) -> Result<Vec<DeviceView>> {
        Ok(self
            .devices()
            .await?
            .into_iter()
            .filter(|d| !d.this_device && d.revoked_at.is_none())
            .collect())
    }

    /// Open a connection to a paired device on `alpn`.
    pub async fn connect(&self, peer: &str, alpn: &[u8]) -> Result<Connection> {
        self.connect_within(peer, alpn, CONNECT_TIMEOUT).await
    }

    /// Like [`Node::connect`], giving up after `limit` (for a UI that wants to
    /// say what's wrong quickly).
    pub async fn connect_within(
        &self,
        peer: &str,
        alpn: &[u8],
        limit: Duration,
    ) -> Result<Connection> {
        let addr = self.peer_addr(peer).await?;
        tokio::time::timeout(limit, connect_compat(self.endpoint(), addr, alpn))
            .await
            .context("timed out reaching the device")?
            .context("could not reach the device")
    }

    /// The direct (IP) addresses last known for a paired device.
    pub async fn peer_ip_addrs(&self, peer: &str) -> Result<Vec<std::net::SocketAddr>> {
        Ok(self.peer_addr(peer).await?.ip_addrs().copied().collect())
    }

    async fn peer_addr(&self, peer: &str) -> Result<EndpointAddr> {
        let id: EndpointId = peer.parse().context("bad device id")?;
        let store = self.inner.store.lock().await;
        let replica = Replica::open(&self.inner.replica_path)?;
        if !replica.is_trusted(peer)? {
            bail!("device {peer} is not paired with this one");
        }
        Ok(store
            .sync_peers()?
            .into_iter()
            .find(|p| p.id == peer)
            .and_then(|p| serde_json::from_str::<EndpointAddr>(&p.addr).ok())
            .unwrap_or_else(|| EndpointAddr::from(id)))
    }

    pub fn id(&self) -> &str {
        &self.inner.id
    }

    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// The device's endpoint, for protocols other crates run on it (they do
    /// their own trust checks, see `cs-team`).
    pub fn endpoint(&self) -> &Endpoint {
        self.router.endpoint()
    }

    /// A one-time invite, valid for ten minutes. Waits briefly for a relay
    /// connection so the invite also works from other networks.
    pub async fn invite(&self) -> Result<Invite> {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.endpoint().online()).await;
        let token: String = (0..32)
            .map(|_| format!("{:x}", rand::rng().random_range(0..16u8)))
            .collect();
        self.inner
            .invites
            .lock()
            .unwrap()
            .push((token.clone(), Instant::now() + INVITE_TTL, None));
        Ok(Invite {
            addr: self.endpoint().addr(),
            token,
            name: self.inner.name.clone(),
            relay_token: self.inner.relay_token.clone(),
        })
    }

    /// Pair with the device that made `invite`, then sync with it.
    pub async fn join(&self, invite: &Invite) -> Result<SyncReport> {
        if invite.addr.id == self.endpoint().id() {
            bail!("that pairing code is from this device");
        }
        let conn = tokio::time::timeout(
            CONNECT_TIMEOUT,
            connect_compat(self.endpoint(), invite.addr.clone(), ALPN_PAIR),
        )
        .await
        .context("timed out reaching the other device")??;
        let (mut send, mut recv) = conn.open_bi().await?;
        let req = PairRequest {
            token: invite.token.clone(),
            name: self.inner.name.clone(),
            session_only: false,
        };
        write_frame(&mut send, &serde_json::to_vec(&req)?).await?;
        send.finish()?;
        let reply: PairReply = serde_json::from_slice(&read_frame(&mut recv).await?)?;
        conn.close(0u32.into(), b"paired");
        if !reply.ok {
            bail!("pairing refused: {}", reply.error.unwrap_or_default());
        }
        {
            let mut store = self.inner.store.lock().await;
            self.inner
                .add_paired(&mut store, &invite.addr, &reply.name)
                .await?;
        }
        self.sync_with(&invite.addr.id.to_string()).await
    }

    /// One sync session with a paired device.
    pub async fn sync_with(&self, peer: &str) -> Result<SyncReport> {
        let result = tokio::time::timeout(SESSION_TIMEOUT, self.dial_and_sync(peer))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("sync timed out")));
        let store = self.inner.store.lock().await;
        store.record_sync_result(
            peer,
            result.as_ref().err().map(|e| format!("{e:#}")).as_deref(),
        )?;
        result
    }

    async fn dial_and_sync(&self, peer: &str) -> Result<SyncReport> {
        let conn = self.connect(peer, ALPN_SYNC).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        let mut store = self.inner.store.lock().await;
        let (mut replica, _lock) = open_for_write(&self.inner.replica_path).await?;
        let report = session(&mut store, &mut replica, &mut send, &mut recv, true, peer).await;
        conn.close(0u32.into(), b"done");
        report
    }

    /// Sync with every paired device; one failing doesn't stop the others.
    pub async fn sync_all(&self) -> Result<Vec<(String, Result<SyncReport>)>> {
        let peers: Vec<String> = {
            let _store = self.inner.store.lock().await;
            Replica::open(&self.inner.replica_path)?
                .devices()?
                .into_iter()
                .filter(|d| d.revoked_at.is_none() && d.id != self.inner.id)
                .map(|d| d.id)
                .collect()
        };
        // Session-only devices (the phone web app) have nothing to sync.
        let skip = self.inner.session_only();
        let peers: Vec<String> = peers.into_iter().filter(|p| !skip.contains(p)).collect();
        let mut out = Vec::new();
        for p in peers {
            let r = self.sync_with(&p).await;
            out.push((p, r));
        }
        Ok(out)
    }

    pub async fn devices(&self) -> Result<Vec<DeviceView>> {
        let store = self.inner.store.lock().await;
        let peers = store.sync_peers()?;
        let mut devices = Replica::open(&self.inner.replica_path)?.devices()?;
        // Before the first pairing the registry doesn't list this device yet.
        if !devices.iter().any(|d| d.id == self.inner.id) {
            devices.insert(
                0,
                cs_core::replica::Device {
                    id: self.inner.id.clone(),
                    name: self.inner.name.clone(),
                    added_at: String::new(),
                    revoked_at: None,
                },
            );
        }
        Ok(devices
            .into_iter()
            .map(|d| {
                let peer = peers.iter().find(|p| p.id == d.id);
                DeviceView {
                    this_device: d.id == self.inner.id,
                    last_sync_at: peer.and_then(|p| p.last_sync_at.clone()),
                    last_error: peer.and_then(|p| p.last_error.clone()),
                    id: d.id,
                    name: d.name,
                    added_at: d.added_at,
                    revoked_at: d.revoked_at,
                }
            })
            .collect())
    }

    /// Stop trusting a device. Other devices learn of it on their next sync.
    /// The revoked device keeps whatever it already synced.
    pub async fn revoke(&self, peer: &str) -> Result<()> {
        if peer == self.inner.id {
            bail!("can't revoke this device from itself; revoke it from another device");
        }
        let store = self.inner.store.lock().await;
        let (mut replica, _lock) = open_for_write(&self.inner.replica_path).await?;
        replica.revoke_device(peer, Utc::now())?;
        replica.save()?;
        store.remove_sync_peer(peer)
    }

    /// Sync with all paired devices every `every`, until the node is dropped.
    pub fn spawn_auto_sync(self: &Arc<Self>, every: Duration) -> tokio::task::JoinHandle<()> {
        let node = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(node) = node.upgrade() else { return };
                let _ = node.sync_all().await;
            }
        })
    }

    pub async fn shutdown(&self) {
        let _ = self.router.shutdown().await;
    }
}

/// Runs the Automerge sync protocol over one stream, half duplex: the
/// initiator sends a message (empty if it has none), the responder answers
/// likewise. It ends after a round in which both were empty. The store stays
/// locked for the whole session; see `cs_core::replica`.
async fn session(
    store: &mut Store,
    replica: &mut Replica,
    send: &mut SendStream,
    recv: &mut RecvStream,
    initiator: bool,
    peer: &str,
) -> Result<SyncReport> {
    replica.export(store)?;
    let mut state = SyncState::new();
    for round in 1..=MAX_ROUNDS {
        let done = if initiator {
            let out = replica.sync_message(&mut state);
            write_frame(send, out.as_deref().unwrap_or_default()).await?;
            let input = read_frame(recv).await?;
            if !input.is_empty() {
                replica.receive_sync_message(&mut state, &input)?;
            }
            out.is_none() && input.is_empty()
        } else {
            let input = read_frame(recv).await?;
            if !input.is_empty() {
                replica.receive_sync_message(&mut state, &input)?;
            }
            let out = replica.sync_message(&mut state);
            write_frame(send, out.as_deref().unwrap_or_default()).await?;
            out.is_none() && input.is_empty()
        };
        if done {
            send.finish()?;
            let stats = replica.import(store)?;
            replica.save()?;
            return Ok(SyncReport {
                peer: peer.to_string(),
                rounds: round,
                stats,
            });
        }
    }
    bail!("sync did not settle after {MAX_ROUNDS} rounds")
}

#[derive(Debug, Clone)]
struct PairHandler(Arc<Inner>);

impl ProtocolHandler for PairHandler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        accept_pair(&self.0, &conn)
            .await
            .map_err(|e| AcceptError::from_boxed(e.into()))
    }
}

/// The usage-count label for what just paired: the phone web app (sessions only) or a
/// device that syncs. Nothing about the device itself is counted.
fn paired_device(session_only: bool) -> &'static str {
    if session_only { "web_app" } else { "device" }
}

/// Count a finished pairing (kept only if the person turned usage counts on). Not
/// from tests, so a test run never lands in a real outbox.
fn count_paired(session_only: bool) {
    let event = cs_core::telemetry::Event::DevicePaired { device: paired_device(session_only) };
    if cfg!(test) {
        assert!(event.props().is_some(), "device_paired carries a fixed value");
    } else {
        cs_core::telemetry::record(event);
    }
}

async fn accept_pair(inner: &Inner, conn: &Connection) -> Result<()> {
    let (mut send, mut recv) = conn.accept_bi().await?;
    let req: PairRequest = serde_json::from_slice(&read_frame(&mut recv).await?)?;
    let peer_id = conn.remote_id().to_string();
    let reply = if inner.take_token(&req.token, &peer_id) {
        let mut store = inner.store.lock().await;
        let peer = EndpointAddr::from(conn.remote_id());
        let added = match req.session_only {
            true => inner.mark_session_only(&peer.id.to_string()),
            false => Ok(()),
        };
        match async {
            added?;
            inner.add_paired(&mut store, &peer, &req.name).await
        }
        .await
        {
            Ok(()) => {
                count_paired(req.session_only);
                PairReply {
                    ok: true,
                    name: inner.name.clone(),
                    error: None,
                }
            }
            Err(e) => {
                inner.give_back_token(&req.token, &peer_id);
                PairReply {
                    ok: false,
                    name: inner.name.clone(),
                    error: Some(format!("{e:#}")),
                }
            }
        }
    } else {
        PairReply {
            ok: false,
            name: inner.name.clone(),
            error: Some("the code was already used or has expired".into()),
        }
    };
    write_frame(&mut send, &serde_json::to_vec(&reply)?).await?;
    send.finish()?;
    let _ = tokio::time::timeout(Duration::from_secs(10), conn.closed()).await;
    Ok(())
}

#[derive(Debug, Clone)]
struct SyncHandler(Arc<Inner>);

impl ProtocolHandler for SyncHandler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let peer = conn.remote_id().to_string();
        let result = tokio::time::timeout(SESSION_TIMEOUT, accept_sync(&self.0, &conn, &peer))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("sync timed out")));
        if let Err(e) = &result {
            conn.close(1u32.into(), b"sync failed");
            if let Ok(store) = self.0.store.try_lock() {
                let _ = store.record_sync_result(&peer, Some(&format!("{e:#}")));
            }
        }
        result.map_err(|e| AcceptError::from_boxed(e.into()))
    }
}

async fn accept_sync(inner: &Inner, conn: &Connection, peer: &str) -> Result<()> {
    let (mut send, mut recv) = conn.accept_bi().await?;
    let mut store = tokio::time::timeout(LOCK_WAIT, inner.store.lock())
        .await
        .context("this device is busy syncing")?;
    let (mut replica, _lock) = open_for_write(&inner.replica_path).await?;
    if !replica.is_trusted(peer)? {
        conn.close(2u32.into(), b"not paired");
        bail!("refused sync from unpaired device {peer}");
    }
    if !store.sync_peers()?.iter().any(|p| p.id == peer) {
        store.save_sync_peer(
            peer,
            &serde_json::to_string(&EndpointAddr::from(conn.remote_id()))?,
        )?;
    }
    session(&mut store, &mut replica, &mut send, &mut recv, false, peer).await?;
    store.record_sync_result(peer, None)?;
    drop(store);
    let _ = tokio::time::timeout(Duration::from_secs(10), conn.closed()).await;
    Ok(())
}

/// Open the replica to change it. Other `cs` processes on this machine (say
/// `cs serve` and a `cs sync now`) share the file, so writers hold a file
/// lock for as long as they keep the returned handle.
async fn open_for_write(path: &Path) -> Result<(Replica, std::fs::File)> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok((Replica::open(path)?, lock)),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            Err(std::fs::TryLockError::WouldBlock) => bail!("another cs process is syncing"),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

/// This device's key, as [`Node::start`] uses it (created on first use), for
/// signing without starting a node.
pub fn device_key(data_dir: &Path) -> Result<SecretKey> {
    load_or_create_key(&data_dir.join("sync").join("device.key"))
}

/// Length-prefixed frames, as every protocol on the endpoint uses them.
pub async fn write_frame(send: &mut SendStream, bytes: &[u8]) -> Result<()> {
    send.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    send.write_all(bytes).await?;
    Ok(())
}

pub async fn read_frame(recv: &mut RecvStream) -> Result<Vec<u8>> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len)
        .await
        .context("peer closed the stream")?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        bail!("message too large ({len} bytes)");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .context("peer closed the stream")?;
    Ok(buf)
}

/// The device key: its identity to other devices. Never leaves this device.
fn load_or_create_key(path: &Path) -> Result<SecretKey> {
    if let Ok(bytes) = std::fs::read(path) {
        let bytes: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .context("device key is corrupt")?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let key = SecretKey::generate();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_private(path, &key.to_bytes())?;
    Ok(key)
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    Ok(std::fs::write(path, bytes)?)
}

fn default_device_name() -> String {
    // Phones have no useful host name ("localhost"); say what they are.
    if cfg!(target_os = "android") {
        return "Android phone".into();
    }
    if cfg!(target_os = "ios") {
        return "iPhone".into();
    }
    // Windows names the computer in COMPUTERNAME (its `hostname` has no -s).
    if cfg!(windows)
        && let Some(name) = std::env::var("COMPUTERNAME").ok().filter(|n| !n.trim().is_empty())
    {
        return name;
    }
    std::process::Command::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "device".into())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// JSON for a sync result list, as the CLI and UI show it.
pub fn results_json(results: &[(String, Result<SyncReport>)]) -> Value {
    json!(
        results
            .iter()
            .map(|(peer, r)| match r {
                Ok(rep) => json!({"peer": peer, "ok": true, "report": rep}),
                Err(e) => json!({"peer": peer, "ok": false, "error": format!("{e:#}")}),
            })
            .collect::<Vec<_>>()
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pairing_count_tests {
    use super::*;

    /// A finished pairing is counted by kind only: the web app or a syncing device.
    #[test]
    fn pairing_is_counted_by_kind_only() {
        assert_eq!(paired_device(true), "web_app");
        assert_eq!(paired_device(false), "device");
        for session_only in [true, false] {
            let event = cs_core::telemetry::Event::DevicePaired { device: paired_device(session_only) };
            assert_eq!(event.name(), "device_paired");
            assert!(event.props().is_some(), "both kinds are in the fixed list");
        }
    }
}
