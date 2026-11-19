//! The team library, peer to peer: files and codebases members share, kept
//! in each member's library (`cs_library`) and exchanged over the team's sync
//! link instead of a bucket.
//!
//! - **Collections** (their manifests) belong to a team and are signed by the
//!   member who shared each version, like learnings. The newest version of a
//!   collection wins; a removal is a version too, so it spreads the same way.
//! - **Search indexes** travel with the manifests, so every member can search
//!   the whole library at once without any file contents.
//! - **File contents** stay with whoever has them and are fetched on demand
//!   from any member who is online, checked against their hash, and cached.
//!   A member only hands out files of collections in a team the asker is in.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iroh::Endpoint;
use cs_library::remote::{decode_index, encode_index};
use cs_library::store::IndexState;
use cs_library::{Library, Manifest, is_sha256};

use crate::{Kind, Request, State, Teams, log};

/// Search indexes per message; the rest follow on the next sync.
const MAX_INDEX_BYTES: usize = 24 << 20;

/// A collection version this side has: (created_at, signer).
pub(crate) type Have = BTreeMap<String, (String, Option<String>)>;
/// Search indexes on the wire: (file SHA-256, base64 of the gzipped index).
pub(crate) type Indexes = Vec<(String, String)>;

impl Teams {
    pub(crate) fn library(&self) -> Result<Library> {
        let cfg = cs_memory::Config::from_vars(
            self.library_home.clone(),
            self.library_home.join(".env"),
            &HashMap::new(),
        );
        Library::open_at(self.library_home.clone(), cfg)
    }

    /// The team's collections this device has to offer, after signing the
    /// versions made here that weren't yet: those for this team, and those
    /// for no team yet when this is the only team it is in.
    pub(crate) fn lib_prepare(&self, team: &str, state: &State) -> Result<Vec<Manifest>> {
        let mut lib = self.library()?;
        if let Some(me) = state.current(&self.id) {
            let only_team = self.team_for_learning(None).ok().flatten();
            for mut m in lib.store.all_manifests()? {
                let claim = match &m.team {
                    Some(t) => t == team && m.sig.is_none(),
                    None => only_team.as_deref() == Some(team),
                };
                if !claim {
                    continue;
                }
                m.team = Some(team.to_string());
                m.by = Some(self.id.clone());
                m.author = me.name.clone();
                m.sig = Some(log::sign(&self.key, &m.signed_bytes()));
                let key = version_key(&m);
                lib.store.put_collection(&m, None, false, Some(&key))?;
            }
        }
        Ok(lib
            .store
            .all_manifests()?
            .into_iter()
            .filter(|m| m.team.as_deref() == Some(team) && m.sig.is_some())
            .collect())
    }

    /// What this side has: collection versions, and search indexes for their files.
    pub(crate) fn lib_have(&self, team: &str, state: &State) -> Result<(Have, Vec<String>)> {
        let mine = self.lib_prepare(team, state)?;
        let lib = self.library()?;
        let mut indexes = HashSet::new();
        for m in &mine {
            for f in m.files.iter().filter(|f| f.indexed) {
                if lib.store.index_state(&f.sha256)? == Some(IndexState::Indexed) {
                    indexes.insert(f.sha256.clone());
                }
            }
        }
        let have = mine
            .into_iter()
            .map(|m| (m.collection, (m.created_at, m.by)))
            .collect();
        Ok((have, indexes.into_iter().collect()))
    }

    /// Versions newer than the other side's, with the search indexes it lacks
    /// (base64 of the gzipped index), up to [`MAX_INDEX_BYTES`].
    pub(crate) fn lib_offer(
        &self,
        team: &str,
        state: &State,
        theirs: &Have,
        their_indexes: &[String],
    ) -> Result<(Vec<Manifest>, Indexes)> {
        let lib = self.library()?;
        let have: HashSet<&String> = their_indexes.iter().collect();
        let newer: Vec<Manifest> = self
            .lib_prepare(team, state)?
            .into_iter()
            .filter(|m| {
                theirs
                    .get(&m.collection)
                    .is_none_or(|(at, by)| (&m.created_at, &m.by) > (at, by))
            })
            .collect();
        let mut indexes = Vec::new();
        let mut sent = HashSet::new();
        let mut bytes = 0;
        for f in newer.iter().flat_map(|m| &m.files).filter(|f| f.indexed) {
            if have.contains(&f.sha256) || !sent.insert(f.sha256.clone()) {
                continue;
            }
            let chunks = lib.store.chunks_of(&f.sha256)?;
            if chunks.is_empty() {
                continue;
            }
            let body = encode_index(&chunks)?;
            bytes += body.len();
            if bytes > MAX_INDEX_BYTES {
                break;
            }
            indexes.push((f.sha256.clone(), STANDARD.encode(body)));
        }
        Ok((newer, indexes))
    }

    /// Store collection versions from another member: each must be for this
    /// team, signed by someone who has been in it, and newer than ours.
    /// Returns how many collections changed.
    pub(crate) fn lib_apply(
        &self,
        team: &str,
        state: &State,
        manifests: Vec<Manifest>,
        indexes: Vec<(String, String)>,
    ) -> Result<usize> {
        let mut lib = self.library()?;
        let mut changed = 0;
        let mut wanted: HashSet<String> = HashSet::new();
        for mut m in manifests {
            let (Some(by), Some(sig)) = (m.by.clone(), m.sig.clone()) else {
                continue;
            };
            let Some(author) = state.ever(&by) else {
                continue;
            };
            if m.team.as_deref() != Some(team)
                || m.validate().is_err()
                || !log::verify_any(&by, &m.accepted_bytes(), &sig)
            {
                continue;
            }
            if lib
                .store
                .any_manifest(&m.collection)?
                .is_some_and(|ours| !m.newer_than(&ours))
            {
                continue;
            }
            m.author = author.name.clone();
            wanted.extend(
                m.files
                    .iter()
                    .filter(|f| f.indexed)
                    .map(|f| f.sha256.clone()),
            );
            lib.store
                .put_collection(&m, None, false, Some(&version_key(&m)))?;
            changed += 1;
        }
        // Only indexes for files of collections just taken, each decoded and checked.
        for (sha, body) in indexes {
            if !is_sha256(&sha) || !wanted.contains(&sha) {
                continue;
            }
            let Ok(gz) = STANDARD.decode(body) else {
                continue;
            };
            if let Ok(chunks) = decode_index(&gz) {
                lib.store.put_chunks(&sha, &chunks)?;
            }
        }
        Ok(changed)
    }

    /// A file of one of `team`'s collections, if this device has it.
    pub(crate) fn lib_blob(&self, team: &str, sha: &str) -> Result<Vec<u8>> {
        anyhow::ensure!(is_sha256(sha), "bad hash");
        let lib = self.library()?;
        let in_team = lib.store.locations(sha, None)?.into_iter().any(|(col, _)| {
            lib.store
                .manifest(&col)
                .ok()
                .flatten()
                .is_some_and(|m| m.team.as_deref() == Some(team))
        });
        if !in_team {
            bail!("no such file in this team's library");
        }
        lib.cached_blob(sha)
            .context("this device doesn't have that file")
    }

    /// Fetch a file from any teammate who has it: members of the teams whose
    /// collections list it, first answer wins. Verified and cached by the caller.
    pub async fn fetch_blob(&self, endpoint: &Endpoint, sha: &str) -> Result<Vec<u8>> {
        anyhow::ensure!(is_sha256(sha), "bad hash");
        let lib = self.library()?;
        let teams: HashSet<String> = lib
            .store
            .locations(sha, None)?
            .into_iter()
            .filter_map(|(col, _)| lib.store.manifest(&col).ok().flatten().and_then(|m| m.team))
            .collect();
        let mut last = anyhow::anyhow!("no teammate has this file (or none is online)");
        for team in teams {
            let Ok(file) = self.load(&team) else { continue };
            let state = file.log.state();
            if state.current(&self.id).is_none() {
                continue;
            }
            for m in state.present().filter(|m| m.id != self.id) {
                let addr = file.addrs.get(&m.id).cloned().unwrap_or_else(|| {
                    iroh::EndpointAddr::from(
                        m.id.parse::<iroh::EndpointId>()
                            .expect("member ids are keys"),
                    )
                });
                let req = Request {
                    team: team.clone(),
                    kind: Kind::Blob,
                    blob: Some(sha.to_string()),
                    ..Request::empty(&team)
                };
                match self.ask(endpoint, &addr, &req).await {
                    Ok(reply) => match reply.blob.map(|b| STANDARD.decode(b)) {
                        Some(Ok(bytes)) if cs_library::sha256_hex(&bytes) == sha => {
                            return Ok(bytes);
                        }
                        _ => last = anyhow::anyhow!("a teammate sent a damaged file"),
                    },
                    Err(e) => last = e,
                }
            }
        }
        Err(last)
    }
}

/// Marks a collection version as handled (the store's `version_key`).
fn version_key(m: &Manifest) -> String {
    format!(
        "p2p:{}:{}:{}",
        m.collection,
        m.created_at,
        m.by.as_deref().unwrap_or_default()
    )
}
