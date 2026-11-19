//! The replicated copy of the user's data: an Automerge document that mirrors
//! the synced SQLite tables, one map per table keyed by row key, one scalar
//! per column. SQLite stays the working store and is treated as an index of
//! the document: a sync session exports local changes into the document,
//! merges with a peer, then imports the merged result back into SQLite.
//!
//! The caller must hold the store for the whole session. Otherwise a row that
//! is in SQLite but not in the merged document is ambiguous: created locally
//! during the session, or deleted by the peer.
//!
//! The document also holds the device registry, so revoking a device on one
//! machine reaches every other paired machine on its next sync.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
pub use automerge::sync::State as SyncState;
use automerge::sync::{self, SyncDoc};
use automerge::transaction::{CommitOptions, Transactable};
use automerge::{ActorId, AutoCommit, ObjId, ObjType, ReadDoc, ScalarValue, Value as AmValue};
use chrono::{DateTime, Utc};
use rusqlite::types::{Value as SqlValue, ValueRef};
use serde::Serialize;

use crate::embed::{self, to_blob};
use crate::store::Store;

struct Table {
    name: &'static str,
    /// Columns that identify a row on every device.
    key: &'static [&'static str],
    /// Device-local columns that are never replicated.
    local: &'static [&'static str],
}

/// Synced tables, parents before children. `llm_calls` (per-device routing
/// stats), `sync_peers` and the vector indexes stay local.
const TABLES: &[Table] = &[
    Table { name: "goals", key: &["id"], local: &[] },
    Table { name: "tasks", key: &["id"], local: &[] },
    Table { name: "task_deps", key: &["task_id", "depends_on"], local: &[] },
    Table { name: "criteria", key: &["task_id", "position"], local: &[] },
    Table { name: "attempts", key: &["uid"], local: &["id"] },
    Table { name: "patterns", key: &["id"], local: &["seq"] },
    Table { name: "goal_patterns", key: &["goal_id", "pattern_id"], local: &[] },
    Table { name: "episodes", key: &["uid"], local: &["id"] },
    Table { name: "test_runs", key: &["id"], local: &["episode_id"] },
];

const DEVICES: &str = "devices";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub added_at: String,
    pub revoked_at: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
pub struct ImportStats {
    pub upserted: usize,
    pub deleted: usize,
    pub orphans_fixed: usize,
    pub reindexed: usize,
}

pub struct Replica {
    doc: AutoCommit,
    path: PathBuf,
}

impl Replica {
    /// Open the document at `path`, or start an empty one.
    pub fn open(path: &Path) -> Result<Self> {
        let doc = match std::fs::read(path) {
            Ok(bytes) => AutoCommit::load(&bytes).with_context(|| format!("loading {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => genesis(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Ok(Self { doc, path: path.to_path_buf() })
    }

    pub fn in_memory() -> Self {
        Self { doc: genesis(), path: PathBuf::new() }
    }

    /// Write the document atomically. Only call this after a successful import,
    /// so the file never holds merged changes that SQLite hasn't seen.
    pub fn save(&mut self) -> Result<()> {
        if self.path.as_os_str().is_empty() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, self.doc.save())?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    // ---- sync protocol ----

    /// The next message for a peer, or None when it has everything we know of.
    pub fn sync_message(&mut self, state: &mut sync::State) -> Option<Vec<u8>> {
        self.doc.sync().generate_sync_message(state).map(sync::Message::encode)
    }

    pub fn receive_sync_message(&mut self, state: &mut sync::State, bytes: &[u8]) -> Result<()> {
        let msg = sync::Message::decode(bytes).context("decoding sync message")?;
        self.doc.sync().receive_sync_message(state, msg)?;
        Ok(())
    }

    // ---- SQLite -> document ----

    /// Record local changes. Only values that differ are written, so a
    /// concurrent edit on another device isn't overwritten by a stale copy.
    pub fn export(&mut self, store: &Store) -> Result<()> {
        for t in TABLES {
            let tobj = ensure_map(&mut self.doc, &automerge::ROOT, t.name)?;
            let cols = synced_columns(store, t)?;
            let mut stmt = store.conn.prepare(&format!("SELECT {} FROM {}", quoted(&cols), t.name))?;
            let mut rows = stmt.query([])?;
            let mut seen = HashSet::new();
            while let Some(r) = rows.next()? {
                let values =
                    (0..cols.len()).map(|i| r.get_ref(i).map(to_scalar)).collect::<rusqlite::Result<Vec<_>>>()?;
                let key = row_key(t, &cols, &values);
                let robj = ensure_map(&mut self.doc, &tobj, &key)?;
                for (c, v) in cols.iter().zip(values) {
                    let current = match self.doc.get(&robj, c.as_str())? {
                        Some((AmValue::Scalar(s), _)) => Some(s.into_owned()),
                        _ => None,
                    };
                    if current.as_ref() != Some(&v) {
                        self.doc.put(&robj, c.as_str(), v)?;
                    }
                }
                seen.insert(key);
            }
            let gone: Vec<String> = self.doc.keys(&tobj).filter(|k| !seen.contains(k)).collect();
            for k in gone {
                self.doc.delete(&tobj, k.as_str())?;
            }
        }
        self.doc.commit();
        Ok(())
    }

    // ---- document -> SQLite ----

    /// Make SQLite match the document, then repair what the merge can't know
    /// about: rows orphaned by a concurrent delete and the vector indexes.
    pub fn import(&self, store: &mut Store) -> Result<ImportStats> {
        let mut stats = ImportStats::default();
        let old_triggers: HashMap<String, String> = {
            let mut stmt = store.conn.prepare("SELECT id, trigger FROM patterns")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let specs: Vec<(&Table, Vec<String>)> =
            TABLES.iter().map(|t| Ok((t, synced_columns(store, t)?))).collect::<Result<_>>()?;

        let tx = store.conn.transaction()?;
        tx.pragma_update(None, "defer_foreign_keys", true)?;
        for (t, cols) in &specs {
            let tobj = match self.doc.get(automerge::ROOT, t.name)? {
                Some((AmValue::Object(ObjType::Map), id)) => Some(id),
                _ => None,
            };
            let mut keep = HashSet::new();
            for key in tobj.iter().flat_map(|o| self.doc.keys(o)) {
                let Some((AmValue::Object(ObjType::Map), robj)) = self.doc.get(tobj.as_ref().unwrap(), key.as_str())?
                else {
                    continue;
                };
                // Columns a peer with an older schema didn't send keep their defaults.
                let mut present = Vec::new();
                let mut values = Vec::new();
                for c in cols {
                    if let Some((AmValue::Scalar(s), _)) = self.doc.get(&robj, c.as_str())? {
                        present.push(c.clone());
                        values.push(to_sql(&s));
                    }
                }
                if t.key.iter().any(|k| !present.iter().any(|p| p == k)) {
                    continue;
                }
                let updates: Vec<String> = present
                    .iter()
                    .filter(|c| !t.key.contains(&c.as_str()))
                    .map(|c| format!("\"{c}\" = excluded.\"{c}\""))
                    .collect();
                let action = if updates.is_empty() {
                    "NOTHING".to_string()
                } else {
                    format!("UPDATE SET {}", updates.join(", "))
                };
                let sql = format!(
                    "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT({}) DO {action}",
                    t.name,
                    quoted(&present),
                    vec!["?"; present.len()].join(", "),
                    t.key.join(", "),
                );
                tx.execute(&sql, rusqlite::params_from_iter(values))?;
                stats.upserted += 1;
                keep.insert(key);
            }

            let key_cols: Vec<String> = t.key.iter().map(|k| k.to_string()).collect();
            let stale: Vec<i64> = {
                let mut stmt = tx.prepare(&format!("SELECT rowid, {} FROM {}", quoted(&key_cols), t.name))?;
                let mut rows = stmt.query([])?;
                let mut stale = Vec::new();
                while let Some(r) = rows.next()? {
                    let values = (1..=key_cols.len())
                        .map(|i| r.get_ref(i).map(to_scalar))
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    if !keep.contains(&row_key(t, &key_cols, &values)) {
                        stale.push(r.get(0)?);
                    }
                }
                stale
            };
            for rowid in stale {
                stats.deleted += tx.execute(&format!("DELETE FROM {} WHERE rowid = ?1", t.name), [rowid])?;
            }
        }
        stats.orphans_fixed = fix_orphans(&tx)?;
        stats.reindexed = reindex(&tx, &old_triggers)?;
        tx.commit()?;
        Ok(stats)
    }

    // ---- devices ----

    pub fn devices(&self) -> Result<Vec<Device>> {
        let Some((AmValue::Object(ObjType::Map), dobj)) = self.doc.get(automerge::ROOT, DEVICES)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for id in self.doc.keys(&dobj) {
            let Some((AmValue::Object(ObjType::Map), o)) = self.doc.get(&dobj, id.as_str())? else {
                continue;
            };
            let s = |k: &str| -> Result<Option<String>> {
                Ok(match self.doc.get(&o, k)? {
                    Some((AmValue::Scalar(v), _)) => match v.as_ref() {
                        ScalarValue::Str(s) => Some(s.to_string()),
                        _ => None,
                    },
                    _ => None,
                })
            };
            out.push(Device {
                name: s("name")?.unwrap_or_default(),
                added_at: s("added_at")?.unwrap_or_default(),
                revoked_at: s("revoked_at")?,
                id,
            });
        }
        Ok(out)
    }

    /// A device may sync if it was paired and has not been revoked.
    pub fn is_trusted(&self, id: &str) -> Result<bool> {
        Ok(self.devices()?.iter().any(|d| d.id == id && d.revoked_at.is_none()))
    }

    /// Add or rename a device. A revoked device can't be added back under the
    /// same identity: it has to pair again with a new one.
    pub fn add_device(&mut self, id: &str, name: &str, now: DateTime<Utc>) -> Result<()> {
        if let Some(d) = self.devices()?.into_iter().find(|d| d.id == id)
            && d.revoked_at.is_some()
        {
            bail!("device {id} was revoked");
        }
        let dobj = ensure_map(&mut self.doc, &automerge::ROOT, DEVICES)?;
        let o = ensure_map(&mut self.doc, &dobj, id)?;
        self.doc.put(&o, "name", name)?;
        if self.doc.get(&o, "added_at")?.is_none() {
            self.doc.put(&o, "added_at", now.to_rfc3339())?;
        }
        self.doc.commit();
        Ok(())
    }

    /// Trust a revoked device again. Only for a device that just presented a
    /// pairing code this device made, which is the person approving it anew.
    pub fn readmit_device(&mut self, id: &str) -> Result<()> {
        if let Some(dobj) = self.doc.get(automerge::ROOT, DEVICES)?.map(|(_, o)| o)
            && let Some((AmValue::Object(ObjType::Map), o)) = self.doc.get(&dobj, id)?
            && self.doc.get(&o, "revoked_at")?.is_some()
        {
            self.doc.delete(&o, "revoked_at")?;
            self.doc.commit();
        }
        Ok(())
    }

    pub fn revoke_device(&mut self, id: &str, now: DateTime<Utc>) -> Result<()> {
        let Some(dobj) = self.doc.get(automerge::ROOT, DEVICES)?.map(|(_, o)| o) else {
            bail!("no device {id}");
        };
        let Some((AmValue::Object(ObjType::Map), o)) = self.doc.get(&dobj, id)? else {
            bail!("no device {id}");
        };
        self.doc.put(&o, "revoked_at", now.to_rfc3339())?;
        self.doc.commit();
        Ok(())
    }
}

/// Every device starts from the same first change, which creates the top-level
/// maps with a fixed actor and timestamp, so its hash is identical everywhere.
/// If each device created its own `goals` map instead, the maps would be
/// concurrent puts on the same key and one device's whole table would lose.
/// A table added in a later version must be added here too (at the end, so
/// the change stays deterministic for that version).
fn genesis() -> AutoCommit {
    let mut doc = AutoCommit::new().with_actor(ActorId::from(crate::legacy::GENESIS_ACTOR));
    for name in TABLES.iter().map(|t| t.name).chain([DEVICES]) {
        doc.put_object(automerge::ROOT, name, ObjType::Map).expect("fresh document");
    }
    doc.commit_with(CommitOptions::default().with_time(0));
    doc.set_actor(ActorId::random());
    doc
}

/// A device this one has dialed or been dialed by, and how that went.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SyncPeer {
    pub id: String,
    /// JSON-encoded address (endpoint id plus any relay/IP addresses).
    pub addr: String,
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
}

impl Store {
    pub fn sync_peers(&self) -> Result<Vec<SyncPeer>> {
        let mut stmt = self.conn.prepare("SELECT id, addr, last_sync_at, last_error FROM sync_peers ORDER BY id")?;
        let peers = stmt
            .query_map([], |r| {
                Ok(SyncPeer { id: r.get(0)?, addr: r.get(1)?, last_sync_at: r.get(2)?, last_error: r.get(3)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(peers)
    }

    /// Remember where a device can be reached; keeps its sync history.
    pub fn save_sync_peer(&self, id: &str, addr: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_peers (id, addr) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET addr = excluded.addr",
            [id, addr],
        )?;
        Ok(())
    }

    pub fn record_sync_result(&self, id: &str, error: Option<&str>) -> Result<()> {
        match error {
            None => self.conn.execute(
                "UPDATE sync_peers SET last_sync_at = ?2, last_error = NULL WHERE id = ?1",
                rusqlite::params![id, Utc::now().to_rfc3339()],
            )?,
            Some(e) => self.conn.execute("UPDATE sync_peers SET last_error = ?2 WHERE id = ?1", [id, e])?,
        };
        Ok(())
    }

    pub fn remove_sync_peer(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sync_peers WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn ensure_map(doc: &mut AutoCommit, parent: &ObjId, key: &str) -> Result<ObjId> {
    Ok(match doc.get(parent, key)? {
        Some((AmValue::Object(ObjType::Map), id)) => id,
        _ => doc.put_object(parent, key, ObjType::Map)?,
    })
}

fn synced_columns(store: &Store, t: &Table) -> Result<Vec<String>> {
    let mut stmt = store.conn.prepare(&format!("SELECT name FROM pragma_table_info('{}')", t.name))?;
    let cols = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|c| !t.local.contains(&c.as_str()))
        .collect();
    Ok(cols)
}

fn quoted(cols: &[String]) -> String {
    cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ")
}

/// The document key for a row: its key column values joined by '/'.
fn row_key(t: &Table, cols: &[String], values: &[ScalarValue]) -> String {
    t.key
        .iter()
        .map(|k| {
            let i = cols.iter().position(|c| c == k).expect("key column is synced");
            match &values[i] {
                ScalarValue::Str(s) => s.to_string(),
                ScalarValue::Int(n) => n.to_string(),
                other => other.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn to_scalar(v: ValueRef<'_>) -> ScalarValue {
    match v {
        ValueRef::Null => ScalarValue::Null,
        ValueRef::Integer(n) => ScalarValue::Int(n),
        ValueRef::Real(f) => ScalarValue::F64(f),
        ValueRef::Text(t) => ScalarValue::Str(String::from_utf8_lossy(t).as_ref().into()),
        ValueRef::Blob(b) => ScalarValue::Bytes(b.to_vec()),
    }
}

fn to_sql(v: &ScalarValue) -> SqlValue {
    match v {
        ScalarValue::Int(n) => SqlValue::Integer(*n),
        ScalarValue::Uint(n) => SqlValue::Integer(*n as i64),
        ScalarValue::F64(f) => SqlValue::Real(*f),
        ScalarValue::Str(s) => SqlValue::Text(s.to_string()),
        ScalarValue::Bytes(b) => SqlValue::Blob(b.clone()),
        ScalarValue::Boolean(b) => SqlValue::Integer(*b as i64),
        _ => SqlValue::Null,
    }
}

/// A peer can add a child (say a task) to a parent another peer deleted at
/// the same time. Drop such rows, or clear the reference where it's optional.
fn fix_orphans(tx: &rusqlite::Transaction<'_>) -> Result<usize> {
    let mut fixed = 0;
    loop {
        let violations: Vec<(String, i64, i64)> = {
            let mut stmt = tx.prepare("PRAGMA foreign_key_check")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?
        };
        if violations.is_empty() {
            return Ok(fixed);
        }
        for (table, rowid, fk) in violations {
            let (column, on_delete): (String, String) = tx.query_row(
                &format!("SELECT \"from\", on_delete FROM pragma_foreign_key_list('{table}') WHERE id = ?1"),
                [fk],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if on_delete == "SET NULL" {
                tx.execute(&format!("UPDATE {table} SET \"{column}\" = NULL WHERE rowid = ?1"), [rowid])?;
            } else {
                tx.execute(&format!("DELETE FROM {table} WHERE rowid = ?1"), [rowid])?;
            }
            fixed += 1;
        }
    }
}

/// Bring the vector indexes in line with the imported rows.
fn reindex(tx: &rusqlite::Transaction<'_>, old_triggers: &HashMap<String, String>) -> Result<usize> {
    let ids = |sql: &str| -> Result<HashSet<i64>> {
        let mut stmt = tx.prepare(sql)?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    };
    let mut changed = 0;

    let indexed = ids("SELECT rowid FROM pattern_vec")?;
    let patterns: Vec<(i64, String, String)> = {
        let mut stmt = tx.prepare("SELECT seq, id, trigger FROM patterns")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let live: HashSet<i64> = patterns.iter().map(|p| p.0).collect();
    for seq in indexed.difference(&live) {
        tx.execute("DELETE FROM pattern_vec WHERE rowid = ?1", [seq])?;
    }
    for (seq, id, trigger) in &patterns {
        if indexed.contains(seq) && old_triggers.get(id) == Some(trigger) {
            continue;
        }
        tx.execute("DELETE FROM pattern_vec WHERE rowid = ?1", [seq])?;
        tx.execute(
            "INSERT INTO pattern_vec (rowid, embedding) VALUES (?1, ?2)",
            rusqlite::params![seq, to_blob(&embed::embed(trigger)?)],
        )?;
        changed += 1;
    }

    let indexed = ids("SELECT rowid FROM episode_vec")?;
    let episodes: Vec<(i64, String)> = {
        let mut stmt =
            tx.prepare("SELECT id, CASE WHEN embed_text = '' THEN summary ELSE embed_text END FROM episodes")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let live: HashSet<i64> = episodes.iter().map(|e| e.0).collect();
    for id in indexed.difference(&live) {
        tx.execute("DELETE FROM episode_vec WHERE rowid = ?1", [id])?;
    }
    for (id, text) in episodes.iter().filter(|e| !indexed.contains(&e.0)) {
        tx.execute(
            "INSERT INTO episode_vec (rowid, embedding) VALUES (?1, ?2)",
            rusqlite::params![id, to_blob(&embed::embed(text)?)],
        )?;
        changed += 1;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests;
