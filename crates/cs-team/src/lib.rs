//! Teams: learnings shared with teammates peer to peer, end-to-end encrypted,
//! so no server can read them, and with no account. Setting one up takes a team name, your
//! name, and an invite link for each teammate.
//!
//! - **Members and roles** live in a signed member log ([`log`]) that every
//!   member keeps and checks. Admins invite, remove and change roles.
//! - **Invites** are links holding an admin's signed, single-use grant and the
//!   addresses of a few members. The new member can join through any of them;
//!   the admin need not be online.
//! - **Sync** runs on the device's iroh endpoint (`cs_sync::Node`): two members
//!   exchange their member logs, then the team learnings the other lacks. A
//!   member passes on everything it has, so learnings spread even between
//!   members who are never online at the same time as each other.
//! - **Learnings** are signed by the device that shared them, so a member can
//!   pass on a teammate's learning but not forge one. Readers take the
//!   author's name from the member log.
//!
//! Files: `<data dir>/teams/<team id>.json` holds the member log plus the
//! addresses and sync status of members, as this device last knew them.
//! Learnings stay in the learning-memory ledger (`cs_memory::Ledger`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use cs_memory::forget::Deletion;
use cs_memory::{Episode, Ledger, Space, ledger::Origin};
use cs_sync::{read_frame, write_frame};
use serde::{Deserialize, Serialize};

pub mod api;
pub mod backup;
mod library;
pub mod log;

pub use backup::{BackupConf, BackupKey, RestoreReport};
pub use log::{Grant, Log, Member, Op, Role, State};

pub const ALPN: &[u8] = b"commonshell/team/1";
const LINK_PREFIX: &str = "cs://team/";
/// How long an invite link works (once).
pub const INVITE_DAYS: i64 = 7;
/// Other members' addresses an invite carries besides the inviter's, so it
/// still works when the inviter is offline. Few, to keep the QR code small.
const LINK_EXTRA_ADDRS: usize = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A whole connection: sync, then the library (indexes can be large).
const SESSION_TIMEOUT: Duration = Duration::from_secs(180);
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// An invite: what a new member pastes or scans.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub team: String,
    /// The team's name when the invite was made.
    pub name: String,
    pub grant: Grant,
    /// Members to join through, the inviter first.
    pub addrs: Vec<EndpointAddr>,
}

impl Link {
    pub fn encode(&self) -> String {
        format!(
            "{LINK_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).expect("link serializes"))
        )
    }

    pub fn decode(text: &str) -> Result<Self> {
        let text = text.trim();
        // Or a link from before the rename, with the old prefix.
        let body = text
            .strip_prefix(LINK_PREFIX)
            .or_else(|| text.strip_prefix(cs_core::legacy::TEAM_LINK_PREFIX))
            .context("not a Commonshell team invite (it starts with cs://team/)")?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body.trim_end_matches('/'))
            .context("the invite link is damaged")?;
        let link: Link = serde_json::from_slice(&bytes).context("the invite link is damaged")?;
        if link.team != link.grant.team || !link.grant.verify() {
            bail!("the invite link is damaged");
        }
        Ok(link)
    }

    pub fn qr_svg(&self) -> Result<String> {
        let code = qrcode::QrCode::new(self.encode())?;
        Ok(code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(240, 240)
            .quiet_zone(true)
            .build())
    }
}

/// A team as the UI shows it.
#[derive(Debug, Clone, Serialize)]
pub struct TeamView {
    pub id: String,
    pub name: String,
    /// This device's role; `None` once it left or was removed.
    pub role: Option<Role>,
    pub members: Vec<MemberView>,
    /// Backup from this device, when on.
    pub backup: Option<BackupView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupView {
    pub dir: PathBuf,
    pub last_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemberView {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub this_device: bool,
    pub joined_at: String,
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SyncReport {
    pub peer: String,
    /// Member-log entries this device didn't have.
    pub entries: usize,
    pub received: usize,
    pub sent: usize,
    /// Library collections this device took (new or changed).
    pub collections: usize,
    /// The library exchange failed (the learnings still synced).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PeerStatus {
    last_sync_at: Option<String>,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TeamFile {
    log: Log,
    #[serde(default)]
    addrs: BTreeMap<String, EndpointAddr>,
    #[serde(default)]
    peers: BTreeMap<String, PeerStatus>,
    /// Backup keys by id, shared only with members (see [`backup`]).
    #[serde(default)]
    keys: BTreeMap<String, BackupKey>,
    /// What each member works on, as [`project_code`]s, told by the member itself.
    #[serde(default)]
    projects: BTreeMap<String, BTreeSet<String>>,
    /// This device's backup of the team, if on. Not synced.
    #[serde(default)]
    backup: Option<BackupConf>,
}

/// What a stream is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    /// Member log, learnings and backup keys (or, with a grant, joining).
    #[default]
    Sync,
    /// Library collections and their search indexes.
    Library,
    /// One file's contents.
    Blob,
}

/// First message on a stream.
#[derive(Debug, Serialize, Deserialize)]
struct Request {
    team: String,
    #[serde(default)]
    kind: Kind,
    /// Library: the collection versions the sender has, and its search indexes.
    #[serde(default)]
    collections: library::Have,
    #[serde(default)]
    indexes: Vec<String>,
    /// Blob: the file wanted (SHA-256).
    #[serde(default)]
    blob: Option<String>,
    /// Joining: shows the grant to get the member log, before signing the
    /// join entry against it. Nothing else is sent or answered.
    #[serde(default)]
    grant: Option<Grant>,
    #[serde(default)]
    entries: Vec<log::Entry>,
    #[serde(default)]
    addrs: BTreeMap<String, EndpointAddr>,
    /// Team learnings the sender has (UUIDs).
    #[serde(default)]
    have: Vec<String>,
    /// What the sender works on ([`project_code`]); `None` from older versions.
    #[serde(default)]
    projects: Option<BTreeSet<String>>,
    /// Signed deletions of team learnings the sender knows.
    #[serde(default)]
    deleted: Vec<Deletion>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    entries: Vec<log::Entry>,
    #[serde(default)]
    addrs: BTreeMap<String, EndpointAddr>,
    #[serde(default)]
    have: Vec<String>,
    #[serde(default)]
    projects: Option<BTreeSet<String>>,
    #[serde(default)]
    episodes: Vec<Episode>,
    /// Signed deletions of team learnings the responder knows.
    #[serde(default)]
    deleted: Vec<Deletion>,
    /// Backup keys, once the asker is known to be a member.
    #[serde(default)]
    keys: BTreeMap<String, BackupKey>,
    /// Library: newer collection versions, the search indexes the asker
    /// lacks (sha, base64), and what this side has.
    #[serde(default)]
    collections: Vec<cs_library::Manifest>,
    #[serde(default)]
    lib_indexes: Vec<(String, String)>,
    #[serde(default)]
    lib_have: library::Have,
    #[serde(default)]
    have_indexes: Vec<String>,
    /// Blob: the file, base64.
    #[serde(default)]
    blob: Option<String>,
}

impl Request {
    fn empty(team: &str) -> Self {
        Self {
            team: team.to_string(),
            kind: Kind::Sync,
            collections: Default::default(),
            indexes: Vec::new(),
            blob: None,
            grant: None,
            entries: Vec::new(),
            addrs: BTreeMap::new(),
            have: Vec::new(),
            projects: None,
            deleted: Vec::new(),
        }
    }
}

/// Last message: the learnings the responder lacked, and backup keys.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Final {
    #[serde(default)]
    episodes: Vec<Episode>,
    #[serde(default)]
    keys: BTreeMap<String, BackupKey>,
    /// Library: what the responder lacked.
    #[serde(default)]
    collections: Vec<cs_library::Manifest>,
    #[serde(default)]
    lib_indexes: Vec<(String, String)>,
}

/// A repository as members name it to each other: a hash, different in every
/// team, that only says something to someone who knows the repository.
fn project_code(team: &str, repo: &str) -> String {
    cs_library::sha256_hex(format!("commonshell-project-v1\n{team}\n{repo}").as_bytes())
}

/// The home folder's name: the "project" of work done there.
fn home_name() -> Option<String> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(Path::new(&home).file_name()?.to_string_lossy().into_owned())
}

pub struct Teams {
    dir: PathBuf,
    ledger: PathBuf,
    /// The team library's folder (`cs_library`).
    library_home: PathBuf,
    key: SecretKey,
    id: String,
    /// Per team, what automatic sharing last looked at: the projects (see
    /// `projects_for`) and how many private learnings there were.
    looked: Mutex<HashMap<String, (BTreeMap<String, String>, bool, usize)>>,
    /// Tests turn automatic sharing on per device, not in this user's settings.
    #[cfg(test)]
    sharing: std::sync::atomic::AtomicBool,
    /// How many devices this one is answering right now.
    answering: tokio::sync::watch::Sender<usize>,
}

/// Counts one device as being answered until dropped (also on a timeout).
struct Answering<'a>(&'a tokio::sync::watch::Sender<usize>);

impl<'a> Answering<'a> {
    fn start(count: &'a tokio::sync::watch::Sender<usize>) -> Self {
        count.send_modify(|n| *n += 1);
        Self(count)
    }
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

impl std::fmt::Debug for Teams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Teams")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Teams {
    /// Teams of this device (its key is `cs_sync`'s device key), sharing the
    /// learnings in the ledger at `ledger`.
    pub fn open(data_dir: &Path, ledger: PathBuf) -> Result<Self> {
        let key = cs_sync::device_key(data_dir)?;
        let dir = data_dir.join("teams");
        std::fs::create_dir_all(&dir)?;
        let library_home = std::env::var_os("CS_LIBRARY_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("library"));
        Ok(Self {
            dir,
            ledger,
            library_home,
            id: key.public().to_string(),
            key,
            looked: Mutex::default(),
            #[cfg(test)]
            sharing: cs_memory::Features::default().on(cs_memory::Feature::AutoShare).into(),
            answering: tokio::sync::watch::Sender::new(0),
        })
    }

    /// This device's id in every team.
    pub fn id(&self) -> &str {
        &self.id
    }

    // ---- Local changes -------------------------------------------------

    pub fn create(&self, team_name: &str, member_name: &str) -> Result<TeamView> {
        if team_name.trim().is_empty() {
            bail!("a team needs a name");
        }
        if member_name.trim().is_empty() {
            bail!("say what your teammates should call you");
        }
        let log = Log::create(&self.key, team_name, member_name);
        let team = log.team.clone();
        self.save(
            &team,
            &TeamFile {
                log,
                keys: BTreeMap::from([(
                    uuid::Uuid::new_v4().to_string(),
                    backup::new_key(Vec::new(), 0),
                )]),
                ..Default::default()
            },
        )?;
        cs_core::telemetry::record(cs_core::telemetry::Event::TeamCreated);
        self.view(&team)
    }

    /// Every team this device has a copy of, including ones it was removed from.
    pub fn list(&self) -> Result<Vec<TeamView>> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.dir)? {
            let path = entry?.path();
            let Some(team) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"))
            else {
                continue;
            };
            if uuid::Uuid::parse_str(team).is_ok() {
                out.push(self.view(team)?);
            }
        }
        out.sort_by_key(|t| t.name.to_lowercase());
        Ok(out)
    }

    pub fn view(&self, team: &str) -> Result<TeamView> {
        let file = self.load(team)?;
        let state = file.log.state();
        Ok(TeamView {
            id: team.to_string(),
            name: state.name.clone(),
            role: state.current(&self.id).map(|m| m.role),
            members: state
                .present()
                .map(|m| {
                    let peer = file.peers.get(&m.id);
                    MemberView {
                        id: m.id.clone(),
                        name: m.name.clone(),
                        role: m.role,
                        this_device: m.id == self.id,
                        joined_at: m.joined_at.clone(),
                        last_sync_at: peer.and_then(|p| p.last_sync_at.clone()),
                        last_error: peer.and_then(|p| p.last_error.clone()),
                    }
                })
                .collect(),
            backup: file.backup.map(|b| BackupView {
                dir: b.dir,
                last_at: b.last_at,
                last_error: b.last_error,
            }),
        })
    }

    /// An invite link (admins only). `me` is this device's address now; a few
    /// other members' last known addresses go in too.
    pub fn invite(&self, team: &str, role: Role, me: EndpointAddr) -> Result<Link> {
        let file = self.load(team)?;
        let state = file.log.state();
        if !state.is_admin(&self.id) {
            bail!("only an admin can invite people to {}", state.name);
        }
        let expires = chrono::Utc::now() + chrono::Duration::days(INVITE_DAYS);
        let grant = Grant::new(
            &self.key,
            team,
            role,
            expires.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        );
        let mut addrs = vec![me];
        addrs.extend(
            file.addrs
                .iter()
                .filter(|(id, _)| **id != self.id && state.current(id).is_some())
                .map(|(_, a)| a.clone())
                .take(LINK_EXTRA_ADDRS),
        );
        Ok(Link {
            team: team.to_string(),
            name: state.name,
            grant,
            addrs,
        })
    }

    pub fn remove(&self, team: &str, member: &str) -> Result<TeamView> {
        if member == self.id {
            bail!("to take yourself out of the team, leave it");
        }
        self.change(
            team,
            Op::Remove {
                member: member.to_string(),
            },
        )
    }

    pub fn set_role(&self, team: &str, member: &str, role: Role) -> Result<TeamView> {
        self.change(
            team,
            Op::SetRole {
                member: member.to_string(),
                role,
            },
        )
    }

    pub fn rename(&self, team: &str, name: &str) -> Result<TeamView> {
        self.change(
            team,
            Op::Rename {
                name: name.to_string(),
            },
        )
    }

    /// Leave the team. This device keeps what it has; others stop syncing with it.
    pub fn leave(&self, team: &str) -> Result<TeamView> {
        self.change(team, Op::Leave)
    }

    /// Delete this device's copy of a team it is no longer in.
    pub fn forget(&self, team: &str) -> Result<()> {
        if self.view(team)?.role.is_some() {
            bail!("leave the team before removing it from this device");
        }
        std::fs::remove_file(self.path(team)?)?;
        Ok(())
    }

    fn change(&self, team: &str, op: Op) -> Result<TeamView> {
        self.edit(team, |f| f.log.append(&self.key, op).map(drop))?;
        self.view(team)
    }

    /// Which team a new team learning goes to: `which` (an id or a name), or
    /// the only team this device is in. `None` when it is in none yet: the
    /// learning waits, and goes to the first team it joins.
    pub fn team_for_learning(&self, which: Option<&str>) -> Result<Option<String>> {
        let mine: Vec<TeamView> = self
            .list()?
            .into_iter()
            .filter(|t| t.role.is_some())
            .collect();
        if let Some(w) = which.map(str::trim).filter(|w| !w.is_empty()) {
            return mine
                .iter()
                .find(|t| t.id == w || t.name.eq_ignore_ascii_case(w))
                .map(|t| Some(t.id.clone()))
                .with_context(|| format!("you're not in a team called {w}"));
        }
        match mine.as_slice() {
            [] => Ok(None),
            [only] => Ok(Some(only.id.clone())),
            several => bail!(
                "you're in several teams ({}); say which one with `team`",
                several
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    // ---- Sync ----------------------------------------------------------

    /// Join the team an invite is for, through the first member that answers,
    /// then sync with it.
    pub async fn join(
        &self,
        endpoint: &Endpoint,
        link: &Link,
        member_name: &str,
    ) -> Result<SyncReport> {
        if member_name.trim().is_empty() {
            bail!("say what your teammates should call you");
        }
        if link.grant.expires_at < log::now() {
            bail!("this invite has expired; ask an admin for a new one");
        }
        if self.path(&link.team)?.exists() && self.view(&link.team)?.role.is_some() {
            bail!("you're already in {}", link.name);
        }
        let mut last_err = anyhow::anyhow!("the invite has no members to join through");
        for addr in &link.addrs {
            if addr.id == endpoint.id() {
                bail!("that invite is from this device");
            }
            match self.join_via(endpoint, link, addr, member_name).await {
                Ok(r) => {
                    cs_core::telemetry::record(cs_core::telemetry::Event::TeamJoined);
                    return Ok(r);
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    async fn join_via(
        &self,
        endpoint: &Endpoint,
        link: &Link,
        addr: &EndpointAddr,
        member_name: &str,
    ) -> Result<SyncReport> {
        // 1. Show the grant, get the member log.
        let reply = self
            .ask(
                endpoint,
                addr,
                &Request {
                    grant: Some(link.grant.clone()),
                    ..Request::empty(&link.team)
                },
            )
            .await?;
        let mut log = Log {
            team: link.team.clone(),
            entries: Vec::new(),
        };
        log.merge(reply.entries);
        if log.state().name.is_empty() {
            bail!("the member didn't send a valid member log");
        }
        // 2. Sign the join entry against it, then sync as a member.
        log.append(
            &self.key,
            Op::Join {
                grant: link.grant.clone(),
                member_name: member_name.trim().to_string(),
            },
        )?;
        let mut addrs = reply.addrs;
        addrs.insert(addr.id.to_string(), addr.clone());
        let existing = self.path(&link.team)?.exists();
        if existing {
            self.edit(&link.team, |f| {
                f.log.merge(log.entries.clone());
                f.addrs.extend(addrs.clone());
                Ok(())
            })?;
        } else {
            self.save(
                &link.team,
                &TeamFile {
                    log,
                    addrs,
                    ..Default::default()
                },
            )?;
        }
        self.sync_with(endpoint, &link.team, &addr.id.to_string())
            .await
    }

    /// Sync one team with every other member; one failing doesn't stop the others.
    pub async fn sync_team(
        &self,
        endpoint: &Endpoint,
        team: &str,
    ) -> Result<Vec<(String, Result<SyncReport>)>> {
        let state = self.load(team)?.log.state();
        if state.current(&self.id).is_none() {
            bail!("this device is no longer in {}", state.name);
        }
        let peers: Vec<String> = state
            .present()
            .filter(|m| m.id != self.id)
            .map(|m| m.id.clone())
            .collect();
        let mut out = Vec::new();
        for p in peers {
            let r = self.sync_with(endpoint, team, &p).await;
            out.push((p, r));
        }
        Ok(out)
    }

    /// Sync every team this device is in.
    pub async fn sync_all(
        &self,
        endpoint: &Endpoint,
    ) -> Result<Vec<(String, String, Result<SyncReport>)>> {
        let mut out = Vec::new();
        for t in self.list()?.into_iter().filter(|t| t.role.is_some()) {
            for (peer, r) in self.sync_team(endpoint, &t.id).await? {
                out.push((t.id.clone(), peer, r));
            }
        }
        Ok(out)
    }

    /// Sync every team every `every`, then back up those with backup on,
    /// until `self` is dropped.
    pub fn spawn_auto_sync(
        self: &Arc<Self>,
        endpoint: Endpoint,
        every: Duration,
    ) -> tokio::task::JoinHandle<()> {
        let teams = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(teams) = teams.upgrade() else { return };
                let _ = teams.sync_all(&endpoint).await;
                // Then back up whatever changed, for teams with backup on.
                let _ = teams.backup_all();
            }
        })
    }

    /// One sync with one member, recorded in the member's status.
    pub async fn sync_with(
        &self,
        endpoint: &Endpoint,
        team: &str,
        peer: &str,
    ) -> Result<SyncReport> {
        let result = tokio::time::timeout(SESSION_TIMEOUT, self.exchange(endpoint, team, peer))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("sync timed out")));
        let status = PeerStatus {
            last_sync_at: match &result {
                Ok(_) => Some(log::now()),
                Err(_) => self
                    .load(team)?
                    .peers
                    .get(peer)
                    .and_then(|p| p.last_sync_at.clone()),
            },
            last_error: result.as_ref().err().map(|e| format!("{e:#}")),
        };
        self.edit(team, |f| {
            f.peers.insert(peer.to_string(), status);
            Ok(())
        })?;
        result
    }

    async fn exchange(&self, endpoint: &Endpoint, team: &str, peer: &str) -> Result<SyncReport> {
        let file = self.load(team)?;
        let addr = file.addrs.get(peer).cloned().unwrap_or_else(|| {
            EndpointAddr::from(
                peer.parse::<EndpointId>()
                    .expect("member ids are device keys"),
            )
        });
        let mine = self.prepare(team, &file.log.state())?;
        let deleted = self.deletions(team, &file.log.state())?;
        let mut addrs = file.addrs.clone();
        addrs.insert(self.id.clone(), endpoint.addr());
        let req = Request {
            entries: file.log.entries,
            addrs,
            have: mine.iter().map(|e| e.uuid.clone()).collect(),
            projects: Some(self.my_projects(team)?),
            deleted,
            ..Request::empty(team)
        };

        let conn = connect(endpoint, addr).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        write_frame(&mut send, &serde_json::to_vec(&req)?).await?;
        let reply: Reply = serde_json::from_slice(&read_frame(&mut recv).await?)?;
        if !reply.ok {
            conn.close(0u32.into(), b"refused");
            bail!(
                "{}",
                reply
                    .error
                    .unwrap_or_else(|| "the member refused to sync".into())
            );
        }
        let (entries, state) = self.absorb(team, reply.entries, reply.addrs, Some(peer))?;
        if state.current(peer).is_none() {
            conn.close(0u32.into(), b"not a member");
            bail!("that device is no longer in the team");
        }
        self.works_on(team, peer, reply.projects)?;
        // Deletions first, so a learning deleted elsewhere isn't stored again.
        self.absorb_deletions(team, &state, reply.deleted)?;
        let received = self.import(team, &state, reply.episodes)?;
        self.add_keys(team, reply.keys)?;
        let keys = self.load(team)?.keys;
        let have: std::collections::HashSet<String> = reply.have.into_iter().collect();
        let out: Vec<Episode> = self
            .prepare(team, &state)?
            .into_iter()
            .filter(|e| !have.contains(&e.uuid))
            .collect();
        let sent = out.len();
        write_frame(
            &mut send,
            &serde_json::to_vec(&Final {
                episodes: out,
                keys,
                ..Default::default()
            })?,
        )
        .await?;
        send.finish()?;
        // The responder finishes its side once it has stored them.
        let _ = tokio::time::timeout(Duration::from_secs(10), recv.read_to_end(1024)).await;
        // Then the library, on its own stream: its failing doesn't undo the above.
        let library = self.exchange_library(&conn, team, &state).await;
        conn.close(0u32.into(), b"done");
        Ok(SyncReport {
            peer: peer.to_string(),
            entries,
            received,
            sent,
            collections: *library.as_ref().unwrap_or(&0),
            library_error: library.err().map(|e| format!("{e:#}")),
        })
    }

    /// Library round: send what we have, take what's newer, send what's newer here.
    async fn exchange_library(
        &self,
        conn: &Connection,
        team: &str,
        state: &State,
    ) -> Result<usize> {
        let (have, indexes) = self.lib_have(team, state)?;
        let (mut send, mut recv) = conn.open_bi().await?;
        let req = Request {
            kind: Kind::Library,
            collections: have,
            indexes,
            ..Request::empty(team)
        };
        write_frame(&mut send, &serde_json::to_vec(&req)?).await?;
        let reply: Reply = serde_json::from_slice(&read_frame(&mut recv).await?)?;
        if !reply.ok {
            bail!(
                "{}",
                reply.error.unwrap_or_else(|| "the member refused".into())
            );
        }
        let taken = self.lib_apply(team, state, reply.collections, reply.lib_indexes)?;
        let (collections, lib_indexes) =
            self.lib_offer(team, state, &reply.lib_have, &reply.have_indexes)?;
        write_frame(
            &mut send,
            &serde_json::to_vec(&Final {
                collections,
                lib_indexes,
                ..Default::default()
            })?,
        )
        .await?;
        send.finish()?;
        let _ = tokio::time::timeout(Duration::from_secs(10), recv.read_to_end(1024)).await;
        Ok(taken)
    }

    /// Answer another device: one request per stream, until it closes the
    /// connection.
    async fn respond(&self, conn: &Connection) -> Result<()> {
        let peer = conn.remote_id().to_string();
        while let Ok((mut send, mut recv)) = conn.accept_bi().await {
            let req: Request = serde_json::from_slice(&read_frame(&mut recv).await?)?;
            let reply = match self.answer(&peer, &req) {
                Ok(r) => r,
                Err(e) => Reply {
                    error: Some(format!("{e:#}")),
                    ..Default::default()
                },
            };
            // Sync and library rounds end with the asker's half.
            let more = reply.ok && req.grant.is_none() && req.kind != Kind::Blob;
            write_frame(&mut send, &serde_json::to_vec(&reply)?).await?;
            if more {
                let fin: Final = serde_json::from_slice(&read_frame(&mut recv).await?)?;
                let state = self.load(&req.team)?.log.state();
                if state.current(&peer).is_some() {
                    match req.kind {
                        Kind::Sync => {
                            self.import(&req.team, &state, fin.episodes)?;
                            self.add_keys(&req.team, fin.keys)?;
                        }
                        Kind::Library => {
                            self.lib_apply(&req.team, &state, fin.collections, fin.lib_indexes)?;
                        }
                        Kind::Blob => {}
                    }
                }
                if req.kind == Kind::Sync {
                    self.edit(&req.team, |f| {
                        f.peers.insert(
                            peer.clone(),
                            PeerStatus {
                                last_sync_at: Some(log::now()),
                                last_error: None,
                            },
                        );
                        Ok(())
                    })?;
                }
            }
            send.finish()?;
        }
        Ok(())
    }

    fn answer(&self, peer: &str, req: &Request) -> Result<Reply> {
        let path = self.path(&req.team)?;
        if !path.exists() {
            bail!("this device is not in that team");
        }
        if req.kind != Kind::Sync {
            // Library and files: only between current members.
            let state = self.load(&req.team)?.log.state();
            if state.current(&self.id).is_none() {
                bail!("this device is no longer in the team");
            }
            if state.current(peer).is_none() {
                bail!("you are not a member of this team");
            }
            return Ok(match req.kind {
                Kind::Library => {
                    let (collections, lib_indexes) =
                        self.lib_offer(&req.team, &state, &req.collections, &req.indexes)?;
                    let (lib_have, have_indexes) = self.lib_have(&req.team, &state)?;
                    Reply {
                        ok: true,
                        collections,
                        lib_indexes,
                        lib_have,
                        have_indexes,
                        ..Default::default()
                    }
                }
                _ => {
                    let sha = req.blob.as_deref().context("which file?")?;
                    Reply {
                        ok: true,
                        blob: Some(
                            base64::engine::general_purpose::STANDARD
                                .encode(self.lib_blob(&req.team, sha)?),
                        ),
                        ..Default::default()
                    }
                }
            });
        }
        if let Some(grant) = &req.grant {
            // Someone with an invite, before joining: check it, send the log.
            let file = self.load(&req.team)?;
            let state = file.log.state();
            if grant.team != req.team || !grant.verify() || !state.is_admin(&grant.by) {
                bail!("the invite is not valid (was the admin who made it removed?)");
            }
            if grant.expires_at < log::now() {
                bail!("this invite has expired; ask an admin for a new one");
            }
            let used = file.log.entries.iter().any(|e| {
                matches!(&e.op, Op::Join { grant: g, .. } if g.invite == grant.invite)
                    && state.applied.contains(&e.id)
                    && e.by != peer
            });
            if used {
                bail!("this invite was already used; ask an admin for a new one");
            }
            return Ok(Reply {
                ok: true,
                entries: file.log.entries,
                addrs: file.addrs,
                ..Default::default()
            });
        }
        let (_, state) = self.absorb(
            &req.team,
            req.entries.clone(),
            req.addrs.clone(),
            Some(peer),
        )?;
        if state.current(&self.id).is_none() {
            bail!("this device is no longer in the team");
        }
        if state.current(peer).is_none() {
            bail!("you are not a member of this team");
        }
        self.works_on(&req.team, peer, req.projects.clone())?;
        self.absorb_deletions(&req.team, &state, req.deleted.clone())?;
        let file = self.load(&req.team)?;
        let mine = self.prepare(&req.team, &state)?;
        let deleted = self.deletions(&req.team, &state)?;
        let have: std::collections::HashSet<&String> = req.have.iter().collect();
        Ok(Reply {
            ok: true,
            error: None,
            have: mine.iter().map(|e| e.uuid.clone()).collect(),
            projects: Some(self.my_projects(&req.team)?),
            episodes: mine
                .into_iter()
                .filter(|e| !have.contains(&e.uuid))
                .collect(),
            deleted,
            entries: file.log.entries,
            addrs: file.addrs,
            keys: file.keys,
            ..Default::default()
        })
    }

    /// Merge another member's log entries and addresses. A device's own
    /// address for itself wins over what others last saw. Returns how many
    /// entries were new, and the team after.
    fn absorb(
        &self,
        team: &str,
        entries: Vec<log::Entry>,
        addrs: BTreeMap<String, EndpointAddr>,
        from: Option<&str>,
    ) -> Result<(usize, State)> {
        self.edit(team, |f| {
            let added = f.log.merge(entries);
            for (id, addr) in addrs {
                // An address must be for the id it is filed under.
                if id == self.id || addr.id.to_string() != id {
                    continue;
                }
                if Some(id.as_str()) == from || !f.addrs.contains_key(&id) {
                    f.addrs.insert(id, addr);
                }
            }
            Ok((added, f.log.state()))
        })
    }

    /// Keep backup keys a member sent.
    fn add_keys(&self, team: &str, keys: BTreeMap<String, BackupKey>) -> Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        self.edit(team, |f| {
            for (id, k) in keys {
                f.keys.entry(id).or_insert(k);
            }
            Ok(())
        })
    }

    /// Whether the person turned on automatic sharing (off by default, and when
    /// the settings can't be read).
    fn shares_by_itself(&self) -> bool {
        #[cfg(test)]
        return self.sharing.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(test))]
        cs_memory::Config::load().is_ok_and(|c| c.features.on(cs_memory::Feature::AutoShare))
    }

    /// What this device works on, for teammates to compare with theirs. Nothing
    /// while automatic sharing is off.
    fn my_projects(&self, team: &str) -> Result<BTreeSet<String>> {
        if !self.shares_by_itself() {
            return Ok(BTreeSet::new());
        }
        let ledger = Ledger::open(&self.ledger)?;
        cs_memory::projects::backfill(&ledger)?;
        Ok(cs_memory::projects::repos(&ledger)?.keys().map(|r| project_code(team, r)).collect())
    }

    /// Keep what a member says it works on.
    fn works_on(&self, team: &str, peer: &str, projects: Option<BTreeSet<String>>) -> Result<()> {
        let projects = projects.unwrap_or_default();
        if self.load(team)?.projects.get(peer) == Some(&projects) {
            return Ok(());
        }
        self.edit(team, |f| {
            f.projects.insert(peer.to_string(), projects);
            Ok(())
        })
    }

    /// What to share with a team by itself: the names to share projects under
    /// (folder name → the repository's name), and whether only those. In one
    /// team it gets every project; in several, each gets the projects another
    /// of its members works on too. A folder name two repositories have keeps
    /// its name (one team), or goes only if both are shared (several).
    fn projects_for(&self, team: &str, state: &State, ledger: &Ledger) -> Result<(BTreeMap<String, String>, bool)> {
        cs_memory::projects::backfill(ledger)?;
        let repos = cs_memory::projects::repos(ledger)?;
        let several = self.list()?.iter().filter(|t| t.role.is_some()).count() > 1;
        let file = self.load(team)?;
        let theirs: BTreeSet<&String> = file
            .projects
            .iter()
            .filter(|(id, _)| **id != self.id && state.current(id).is_some())
            .flat_map(|(_, p)| p)
            .collect();
        let mut names: BTreeMap<String, Vec<(&str, bool)>> = BTreeMap::new();
        for (repo, folders) in &repos {
            let ok = !several || theirs.contains(&project_code(team, repo));
            for f in folders {
                names.entry(f.clone()).or_default().push((cs_memory::projects::short(repo), ok));
            }
        }
        let names = names
            .into_iter()
            .filter(|(_, r)| r.iter().all(|(_, ok)| *ok))
            .map(|(f, r)| {
                let name = if r.len() == 1 { r[0].0.to_string() } else { f.clone() };
                (f, name)
            })
            .collect();
        Ok((names, several))
    }

    /// Put what was learned on projects in the team's space (see [`cs_memory::share`]).
    fn auto_share(&self, team: &str, state: &State, ledger: &Ledger) -> Result<()> {
        let (names, only) = self.projects_for(team, state, ledger)?;
        let now = (names, only, ledger.count(Some(Space::Private))?);
        if self.looked.lock().unwrap().get(team) == Some(&now) {
            return Ok(());
        }
        let plan = cs_memory::share::plan(ledger, home_name().as_deref(), &now.0, only)?;
        cs_memory::share::apply(ledger, &plan.share, team)?;
        self.looked.lock().unwrap().insert(team.to_string(), now);
        Ok(())
    }

    /// What automatic sharing would share next.
    pub fn shareable(&self, team: &str) -> Result<cs_memory::share::Plan> {
        let ledger = Ledger::open(&self.ledger)?;
        let (names, only) = self.projects_for(team, &self.load(team)?.log.state(), &ledger)?;
        cs_memory::share::plan(&ledger, home_name().as_deref(), &names, only)
    }

    /// Share that now. Returns how many.
    pub fn share(&self, team: &str) -> Result<usize> {
        let plan = self.shareable(team)?;
        cs_memory::share::apply(&Ledger::open(&self.ledger)?, &plan.share, team)?;
        Ok(plan.share.len())
    }

    /// The team's learnings this device has to offer, after signing the ones
    /// recorded here that weren't yet: those for this team, and those for no
    /// team yet when this is the only team it is in.
    fn prepare(&self, team: &str, state: &State) -> Result<Vec<Episode>> {
        let ledger = Ledger::open(&self.ledger)?;
        if let Some(me) = state.current(&self.id) {
            if self.shares_by_itself() {
                // Whatever goes wrong here, what is already shared still syncs.
                let _ = self.auto_share(team, state, &ledger);
            }
            let only_team = self.team_for_learning(None).ok().flatten();
            for mut e in ledger.local_team()? {
                // Never sign or send a learning that holds a secret.
                if cs_memory::secrets::find(&e.full_text()).is_some() {
                    continue;
                }
                let claim = match &e.team {
                    Some(t) => t == team && e.sig.is_none(),
                    None => only_team.as_deref() == Some(team),
                };
                if !claim {
                    continue;
                }
                e.team = Some(team.to_string());
                e.by = Some(self.id.clone());
                e.author = me.name.clone();
                e.sig = Some(log::sign(&self.key, &e.signed_bytes()));
                ledger.update(&e)?;
            }
        }
        Ok(ledger
            .all(Some(Space::Team))?
            .into_iter()
            .filter(|e| e.team.as_deref() == Some(team) && e.sig.is_some())
            .filter(|e| cs_memory::secrets::find(&e.full_text()).is_none())
            .collect())
    }

    /// Store learnings from another member: each must be for this team and
    /// signed by someone who has been in it. Returns how many were new.
    fn import(&self, team: &str, state: &State, episodes: Vec<Episode>) -> Result<usize> {
        let ledger = Ledger::open(&self.ledger)?;
        let mut added = 0;
        for mut e in episodes {
            let (Some(by), Some(sig)) = (e.by.clone(), e.sig.clone()) else {
                continue;
            };
            let Some(author) = state.ever(&by) else {
                continue;
            };
            if e.space != Space::Team
                || e.team.as_deref() != Some(team)
                || e.validate().is_err()
                || !log::verify_any(&by, &e.accepted_bytes(), &sig)
            {
                continue;
            }
            e.author = author.name.clone();
            if Self::admin_deleted(&ledger, state, &e.uuid)? {
                continue;
            }
            if ledger.insert(&e, Origin::Pulled, None)? {
                added += 1;
            }
        }
        Ok(added)
    }

    // ---- Deleted learnings ---------------------------------------------

    /// The signed deletions to send for `team`. A learning deleted here is
    /// signed for the team first when this device signed the learning (its
    /// author) or is an admin; otherwise it was deleted on this device only.
    fn deletions(&self, team: &str, state: &State) -> Result<Vec<Deletion>> {
        let ledger = Ledger::open(&self.ledger)?;
        let stones = cs_memory::forget::tombstones(&ledger)?;
        let signed: BTreeSet<String> =
            stones.iter().filter_map(|t| t.signed.as_ref()).map(|d| d.uuid.clone()).collect();
        if state.current(&self.id).is_some() {
            for t in stones.iter().filter(|t| t.signed.is_none() && t.team.as_deref() == Some(team)) {
                let mine = t.author_by.as_deref() == Some(self.id.as_str());
                if signed.contains(&t.uuid) || !(mine || state.is_admin(&self.id)) {
                    continue;
                }
                let at = log::now();
                let d = Deletion {
                    sig: log::sign(&self.key, &Deletion::signed_bytes(team, &t.uuid, &at)),
                    uuid: t.uuid.clone(),
                    team: team.to_string(),
                    at,
                    by: self.id.clone(),
                };
                cs_memory::forget::sign_for_team(&ledger, t, d)?;
            }
        }
        let mut out: Vec<Deletion> = Vec::new();
        for d in cs_memory::forget::tombstones(&ledger)?.into_iter().filter_map(|t| t.signed) {
            if d.team == team && !out.contains(&d) {
                out.push(d);
            }
        }
        Ok(out)
    }

    /// Apply other members' deletions: each must be signed by someone who has
    /// been in the team, and that signer must be the learning's author (the
    /// device that signed it) or an admin. A deletion of a learning this
    /// device doesn't have is kept, to pass on and to keep it out later.
    /// Returns how many learnings were deleted here.
    fn absorb_deletions(&self, team: &str, state: &State, deleted: Vec<Deletion>) -> Result<usize> {
        if deleted.is_empty() {
            return Ok(0);
        }
        let ledger = Ledger::open(&self.ledger)?;
        let mut removed = 0;
        for d in deleted {
            if d.team != team || state.ever(&d.by).is_none() || !log::verify(&d.by, &d.bytes(), &d.sig) {
                continue;
            }
            let here = ledger.get(&d.uuid)?;
            if let Some(e) = &here {
                let allowed = e.team.as_deref() == Some(team)
                    && (e.by.as_deref() == Some(d.by.as_str()) || state.is_admin(&d.by));
                if !allowed {
                    continue;
                }
            }
            if cs_memory::forget::apply(&ledger, &d)? && here.is_some() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Whether a team admin deleted the learning (author deletions are kept
    /// out by the ledger itself).
    fn admin_deleted(ledger: &Ledger, state: &State, uuid: &str) -> Result<bool> {
        Ok(cs_memory::forget::tombstones(ledger)?
            .into_iter()
            .filter_map(|t| t.signed)
            .any(|d| d.uuid == uuid && state.is_admin(&d.by)))
    }

    // ---- Files ---------------------------------------------------------

    fn path(&self, team: &str) -> Result<PathBuf> {
        // Team ids come from other devices too: never let one name a path.
        uuid::Uuid::parse_str(team).context("not a team id")?;
        Ok(self.dir.join(format!("{team}.json")))
    }

    fn load(&self, team: &str) -> Result<TeamFile> {
        let path = self.path(team)?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("no team {team} on this device"))?;
        serde_json::from_str(&text).with_context(|| format!("{} is damaged", path.display()))
    }

    fn save(&self, team: &str, file: &TeamFile) -> Result<()> {
        let path = self.path(team)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(file)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Change a team's file under a lock: the app and `cs team` commands
    /// may touch it at the same time.
    fn edit<T>(&self, team: &str, f: impl FnOnce(&mut TeamFile) -> Result<T>) -> Result<T> {
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path(team)?.with_extension("lock"))?;
        let deadline = std::time::Instant::now() + LOCK_WAIT;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(std::fs::TryLockError::WouldBlock) => bail!("the team is busy; try again"),
                Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let mut file = self.load(team)?;
        let out = f(&mut file)?;
        self.save(team, &file)?;
        Ok(out)
    }

    /// Accept team connections on the device's endpoint (see `cs_sync::Node::start_with`).
    pub fn handler(self: &Arc<Self>) -> Handler {
        Handler(self.clone())
    }

    /// Wait until no device is being answered. A new member is in the log
    /// before it has received the learnings, so shut the node down only after
    /// this. Each session ends by itself within `SESSION_TIMEOUT`.
    pub async fn finish_answering(&self) {
        let _ = self.answering.subscribe().wait_for(|n| *n == 0).await;
    }

    /// Ask one member something and read its reply (one stream).
    async fn ask(&self, endpoint: &Endpoint, addr: &EndpointAddr, req: &Request) -> Result<Reply> {
        let conn = connect(endpoint, addr.clone()).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        write_frame(&mut send, &serde_json::to_vec(req)?).await?;
        send.finish()?;
        let reply: Reply = serde_json::from_slice(&read_frame(&mut recv).await?)?;
        conn.close(0u32.into(), b"done");
        if !reply.ok {
            bail!(
                "{}",
                reply.error.unwrap_or_else(|| "the member refused".into())
            );
        }
        Ok(reply)
    }
}

async fn connect(endpoint: &Endpoint, addr: EndpointAddr) -> Result<Connection> {
    tokio::time::timeout(CONNECT_TIMEOUT, cs_sync::connect_compat(endpoint, addr, ALPN))
        .await
        .context("timed out reaching the teammate")?
        .context("could not reach the teammate")
}

#[derive(Debug, Clone)]
pub struct Handler(Arc<Teams>);

impl ProtocolHandler for Handler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let _answering = Answering::start(&self.0.answering);
        let result = tokio::time::timeout(SESSION_TIMEOUT, self.0.respond(&conn))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("team sync timed out")));
        if result.is_err() {
            conn.close(1u32.into(), b"team sync failed");
        }
        result.map_err(|e| AcceptError::from_boxed(e.into()))
    }
}

#[cfg(test)]
mod tests;
