//! Encrypted backup of a team's learnings, for when every device is lost.
//!
//! Each team has a backup key: 32 random bytes that members share with each
//! other over the encrypted sync link, never with anyone else. A member who
//! turns backup on picks a folder, usually one a cloud drive syncs (iCloud
//! Drive, Dropbox, Google Drive, a network share). After each change this
//! device writes a snapshot there: the member log and every team learning,
//! encrypted on this device with XChaCha20-Poly1305. The cloud only ever sees
//! opaque files.
//!
//! When someone leaves or is removed, the next backup makes a new key, so
//! later snapshots are unreadable to them. (They keep what they already had,
//! as with any shared data.)
//!
//! The recovery key (`cskey1.…`) is the current key in text. With it and the
//! folder, `restore` brings the learnings back: into the team, if this device
//! is still in it, or into a new team with the same name, with this device as
//! its admin, if not.
//!
//! File: `CSBK1\n`, a JSON header line `{team, key, nonce}`, then the
//! ciphertext of a JSON [`Snapshot`]. The team id is authenticated data.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use cs_memory::{Episode, Ledger, Space, ledger::Origin};
use serde::{Deserialize, Serialize};

use crate::{Teams, log};

const MAGIC: &[u8] = b"CSBK1\n";

/// A backup file: `.csbackup`, or the extension it had before the rename.
fn is_backup(p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "csbackup" || x == cs_core::legacy::BACKUP_EXTENSION)
}

/// A backup file after its first line: [`MAGIC`], or the one backups made
/// before the rename start with.
fn without_magic(bytes: &[u8]) -> Option<&[u8]> {
    bytes.strip_prefix(MAGIC).or_else(|| bytes.strip_prefix(cs_core::legacy::BACKUP_MAGIC))
}
const KEY_PREFIX: &str = "cskey1.";
/// Snapshots kept per device and team; older ones are deleted.
const KEEP: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupKey {
    /// Base64 of 32 bytes.
    pub key: String,
    pub created_at: String,
    /// Members who had left or been removed when it was made: they never get it.
    #[serde(default)]
    pub excludes: Vec<String>,
    /// Each new key is one more than the newest before it; the highest is current.
    #[serde(default)]
    pub generation: u64,
}

/// Where this device backs a team up to, and how it went. Local: not synced.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BackupConf {
    pub dir: PathBuf,
    #[serde(default)]
    pub last_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    /// What the last snapshot held, to skip writing an identical one.
    #[serde(default)]
    pub last_digest: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Header {
    team: String,
    key: String,
    nonce: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Snapshot {
    team: String,
    name: String,
    entries: Vec<log::Entry>,
    episodes: Vec<Episode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreReport {
    pub team: String,
    /// A new team was made (no device of the old one was left here).
    pub new_team: bool,
    pub learnings: usize,
    pub file: PathBuf,
}

pub(crate) fn new_key(excludes: Vec<String>, generation: u64) -> BackupKey {
    BackupKey {
        key: URL_SAFE_NO_PAD.encode(XChaCha20Poly1305::generate_key(&mut OsRng)),
        created_at: log::now(),
        excludes,
        generation,
    }
}

/// The key new snapshots use: the highest generation; two made at once on
/// different devices tie, and the id decides, the same way everywhere.
pub(crate) fn current(keys: &BTreeMap<String, BackupKey>) -> Option<(&String, &BackupKey)> {
    keys.iter()
        .max_by(|a, b| (a.1.generation, a.0).cmp(&(b.1.generation, b.0)))
}

fn cipher(key: &BackupKey) -> Result<XChaCha20Poly1305> {
    let raw = URL_SAFE_NO_PAD
        .decode(&key.key)
        .context("backup key is damaged")?;
    XChaCha20Poly1305::new_from_slice(&raw).map_err(|_| anyhow::anyhow!("backup key is damaged"))
}

/// A folder-safe name: `Payments-1a2b3c4d`.
fn folder_name(name: &str, team: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{}-{}", clean.trim_matches('-'), &team[..8.min(team.len())])
}

fn expand(dir: &Path) -> PathBuf {
    match dir.to_str().and_then(|d| d.strip_prefix("~/")) {
        Some(rest) => std::env::home_dir().map_or(dir.to_path_buf(), |h| h.join(rest)),
        None => dir.to_path_buf(),
    }
}

impl Teams {
    /// Turn backup on (to `dir`) or off (`None`) for a team on this device.
    pub fn set_backup(&self, team: &str, dir: Option<&Path>) -> Result<()> {
        if self.view(team)?.role.is_none() {
            bail!("this device is no longer in the team");
        }
        let conf = match dir {
            Some(d) => {
                let d = expand(d);
                if !d.is_absolute() {
                    bail!(
                        "choose a full folder path, like ~/Library/Mobile Documents/com~apple~CloudDocs"
                    );
                }
                std::fs::create_dir_all(&d)
                    .with_context(|| format!("can't use {}", d.display()))?;
                Some(BackupConf {
                    dir: d,
                    ..Default::default()
                })
            }
            None => None,
        };
        self.edit(team, |f| {
            f.backup = conf;
            Ok(())
        })
    }

    /// The team's current backup key as text, for restoring after every
    /// device is lost. Made if the team has none yet.
    pub fn recovery_key(&self, team: &str) -> Result<String> {
        self.rotate_if_needed(team)?;
        let f = self.load(team)?;
        let (id, key) = current(&f.keys).context("the team has no backup key")?;
        Ok(format!("{KEY_PREFIX}{team}.{id}.{}", key.key))
    }

    /// A new key when there is none, or when someone left or was removed
    /// after the current one was made (so they can't read new snapshots).
    fn rotate_if_needed(&self, team: &str) -> Result<()> {
        self.edit(team, |f| {
            let state = f.log.state();
            if state.current(&self.id).is_none() {
                return Ok(());
            }
            // Everyone out now (and not back in).
            let mut out: Vec<String> = state
                .members
                .iter()
                .filter(|m| m.removed_at.is_some() && state.current(&m.id).is_none())
                .map(|m| m.id.clone())
                .collect();
            out.sort();
            out.dedup();
            let stale = match current(&f.keys) {
                None => true,
                Some((_, k)) => out.iter().any(|id| !k.excludes.contains(id)),
            };
            if stale {
                let next = f
                    .keys
                    .values()
                    .map(|k| k.generation)
                    .max()
                    .map_or(0, |g| g + 1);
                f.keys
                    .insert(uuid::Uuid::new_v4().to_string(), new_key(out, next));
            }
            Ok(())
        })
    }

    /// Back up every team that has backup on, if anything changed.
    pub fn backup_all(&self) -> Vec<(String, Result<Option<PathBuf>>)> {
        let mut out = Vec::new();
        for t in self.list().unwrap_or_default() {
            if t.role.is_some() && t.backup.is_some() {
                let r = self.backup(&t.id, false);
                out.push((t.id, r));
            }
        }
        out
    }

    /// Write a snapshot of `team` now (or only if something changed, unless
    /// `force`). Returns the file written, if any.
    pub fn backup(&self, team: &str, force: bool) -> Result<Option<PathBuf>> {
        self.rotate_if_needed(team)?;
        let f = self.load(team)?;
        let conf = f.backup.clone().context("backup is off for this team")?;
        let state = f.log.state();
        let result = (|| -> Result<Option<PathBuf>> {
            let (key_id, key) = current(&f.keys).context("the team has no backup key")?;
            let episodes = self.prepare(team, &state)?;
            let mut digest: Vec<&str> = f.log.entries.iter().map(|e| e.id.as_str()).collect();
            digest.extend(episodes.iter().map(|e| e.uuid.as_str()));
            digest.sort();
            digest.push(key_id);
            let digest = changed_digest(&digest.join(","));
            if !force && conf.last_digest.as_deref() == Some(digest.as_str()) {
                return Ok(None);
            }
            let snap = Snapshot {
                team: team.to_string(),
                name: state.name.clone(),
                entries: f.log.entries.clone(),
                episodes,
            };
            let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
            let body = cipher(key)?
                .encrypt(
                    &nonce,
                    Payload {
                        msg: &serde_json::to_vec(&snap)?,
                        aad: team.as_bytes(),
                    },
                )
                .map_err(|_| anyhow::anyhow!("encryption failed"))?;
            let header = Header {
                team: team.to_string(),
                key: key_id.clone(),
                nonce: URL_SAFE_NO_PAD.encode(nonce),
            };
            let folder = conf
                .dir
                .join("Commonshell backups")
                .join(folder_name(&state.name, team));
            std::fs::create_dir_all(&folder)?;
            let me = &self.id[..8];
            let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
            let path = folder.join(format!("{stamp}-{me}.csbackup"));
            let mut bytes = MAGIC.to_vec();
            bytes.extend(serde_json::to_vec(&header)?);
            bytes.push(b'\n');
            bytes.extend(body);
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &path)?;
            // Keep the newest few of this device's snapshots.
            let mut mine: Vec<PathBuf> = std::fs::read_dir(&folder)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    is_backup(p)
                        && p.file_stem()
                            .and_then(|s| s.to_str())
                            .is_some_and(|s| s.ends_with(me))
                })
                .collect();
            mine.sort();
            for old in mine.iter().rev().skip(KEEP) {
                let _ = std::fs::remove_file(old);
            }
            self.edit(team, |f| {
                if let Some(b) = &mut f.backup {
                    b.last_digest = Some(digest.clone());
                }
                Ok(())
            })?;
            Ok(Some(path))
        })();
        self.edit(team, |f| {
            if let Some(b) = &mut f.backup {
                match &result {
                    Ok(Some(_)) => {
                        b.last_at = Some(log::now());
                        b.last_error = None;
                    }
                    Ok(None) => b.last_error = None,
                    Err(e) => b.last_error = Some(format!("{e:#}")),
                }
            }
            Ok(())
        })?;
        result
    }

    /// Bring a team's learnings back from a backup folder (or one file) with
    /// its recovery key.
    pub fn restore(
        &self,
        from: &Path,
        recovery_key: &str,
        member_name: &str,
    ) -> Result<RestoreReport> {
        let (team, key_id, key) = parse_key(recovery_key)?;
        let from = expand(from);
        let file = newest_for(&from, &team, &key_id)?;
        let bytes = std::fs::read(&file)?;
        let rest = without_magic(&bytes).context("not a Commonshell backup")?;
        let split = rest
            .iter()
            .position(|b| *b == b'\n')
            .context("not a Commonshell backup")?;
        let header: Header =
            serde_json::from_slice(&rest[..split]).context("not a Commonshell backup")?;
        let nonce = URL_SAFE_NO_PAD
            .decode(&header.nonce)
            .context("damaged backup")?;
        if nonce.len() != 24 {
            bail!("damaged backup");
        }
        let plain = cipher(&key)?
            .decrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &rest[split + 1..],
                    aad: team.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("the recovery key doesn't open this backup"))?;
        let snap: Snapshot = serde_json::from_slice(&plain)?;
        if snap.team != team {
            bail!("the backup is for another team");
        }
        // The learnings, checked against the member log they came with.
        let mut old_log = log::Log {
            team: team.clone(),
            entries: Vec::new(),
        };
        old_log.merge(snap.entries.clone());
        let old_state = old_log.state();

        let still_in = self.path(&team)?.exists() && self.view(&team)?.role.is_some();
        if still_in {
            let (_, state) = self.absorb(&team, snap.entries, Default::default(), None)?;
            let learnings = self.import(&team, &state, snap.episodes)?;
            self.edit(&team, |f| {
                f.keys.entry(key_id.clone()).or_insert(key.clone());
                Ok(())
            })?;
            return Ok(RestoreReport {
                team,
                new_team: false,
                learnings,
                file,
            });
        }

        // No device of the team is here: start it again, with this device as
        // admin, and share the learnings anew from here.
        if member_name.trim().is_empty() {
            bail!("say what your teammates should call you");
        }
        let new = self.create(&snap.name, member_name)?;
        let ledger = Ledger::open(&self.ledger)?;
        let mut learnings = 0;
        for e in snap.episodes {
            let (Some(by), Some(sig)) = (e.by.clone(), e.sig.clone()) else {
                continue;
            };
            if old_state.ever(&by).is_none() || !log::verify_any(&by, &e.accepted_bytes(), &sig) {
                continue;
            }
            let mut copy = Episode::new(&e.author, Space::Team, e.kind, e.project.clone(), &e.text)
                .with_reason(cs_memory::Reason::new(
                    e.why.as_deref(),
                    e.instead.as_deref(),
                ));
            copy.created_at = e.created_at.clone();
            copy.team = Some(new.id.clone());
            if ledger.insert(&copy, Origin::Local, None)? {
                learnings += 1;
            }
        }
        Ok(RestoreReport {
            team: new.id,
            new_team: true,
            learnings,
            file,
        })
    }
}

fn parse_key(text: &str) -> Result<(String, String, BackupKey)> {
    let text = text.trim();
    // Or a key from before the rename, with the old prefix.
    let body = text
        .strip_prefix(KEY_PREFIX)
        .or_else(|| text.strip_prefix(cs_core::legacy::RECOVERY_KEY_PREFIX))
        .context("not a Commonshell recovery key (it starts with cskey1.)")?;
    let mut parts = body.splitn(3, '.');
    let (Some(team), Some(id), Some(key)) = (parts.next(), parts.next(), parts.next()) else {
        bail!("the recovery key is incomplete");
    };
    uuid::Uuid::parse_str(team).context("the recovery key is damaged")?;
    let k = BackupKey {
        key: key.to_string(),
        created_at: String::new(),
        excludes: Vec::new(),
        generation: 0,
    };
    cipher(&k)?;
    Ok((team.to_string(), id.to_string(), k))
}

/// The newest snapshot for `team` under key `key_id`: `from` itself, or the
/// newest in it or in its `Commonshell backups/*` folders.
fn newest_for(from: &Path, team: &str, key_id: &str) -> Result<PathBuf> {
    if from.is_file() {
        return Ok(from.to_path_buf());
    }
    let mut dirs = vec![from.to_path_buf()];
    // Backups made before the rename are in "Pathfinder backups": still found.
    for d in [from.to_path_buf(), from.join("Commonshell backups"), from.join("Pathfinder backups")] {
        if let Ok(rd) = std::fs::read_dir(&d) {
            dirs.extend(
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_dir()),
            );
        }
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for p in rd.filter_map(|e| e.ok().map(|e| e.path())) {
            if !is_backup(&p) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else {
                continue;
            };
            let Some(rest) = without_magic(&bytes) else {
                continue;
            };
            let Some(split) = rest.iter().position(|b| *b == b'\n') else {
                continue;
            };
            if let Ok(h) = serde_json::from_slice::<Header>(&rest[..split])
                && h.team == team
                && h.key == key_id
            {
                found.push(p);
            }
        }
    }
    // Names start with a UTC timestamp, so the last in order is the newest.
    found.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    found
        .pop()
        .with_context(|| format!("no backup for this team and key in {}", from.display()))
}

/// Notices whether a snapshot would differ from the last one (not
/// cryptographic; a mismatch only means one extra snapshot).
fn changed_digest(s: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}

#[cfg(test)]
mod legacy_tests {
    use super::*;
    use cs_core::legacy;

    /// Backups, their files and recovery keys from before the rename still open.
    #[test]
    fn old_backups_and_recovery_keys_are_read() {
        assert!(is_backup(Path::new("a/x.csbackup")));
        assert!(is_backup(&Path::new("a/x").with_extension(legacy::BACKUP_EXTENSION)));
        assert!(!is_backup(Path::new("a/x.json")));
        let old = [legacy::BACKUP_MAGIC, b"body"].concat();
        assert_eq!(without_magic(&old), Some(&b"body"[..]));
        assert_eq!(without_magic(&[MAGIC, b"body"].concat()), Some(&b"body"[..]));
        assert_eq!(without_magic(b"body"), None);
        let (team, key) = (uuid::Uuid::new_v4().to_string(), new_key(Vec::new(), 0).key);
        for prefix in [KEY_PREFIX, legacy::RECOVERY_KEY_PREFIX] {
            let (t, id, k) = parse_key(&format!("{prefix}{team}.k1.{key}")).unwrap();
            assert_eq!((t.as_str(), id.as_str(), k.key.as_str()), (team.as_str(), "k1", key.as_str()));
        }
        assert!(parse_key(&format!("other1.{team}.k1.{key}")).is_err());
    }
}
