//! The local ledger (SQLite): every episode this machine knows, keyed by UUID,
//! with where it stands — ingested into the graph or not, batched and pushed
//! or not — plus which remote objects have been pulled. All dedupe happens
//! here, so ingestion and sync can be re-run any number of times.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{Episode, Space};

pub struct Ledger {
    conn: Connection,
}

/// Where an episode came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Recorded on this machine.
    Local,
    /// Downloaded from the team log or a snapshot.
    Pulled,
}

/// Graph ingestion state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingest {
    Pending,
    /// Sent (or the send timed out), not yet seen in the graph. Graphiti
    /// accepts episodes into a queue and extracts them later; extraction can
    /// fail, so an episode only counts once it is in the graph.
    Attempted,
    Done,
}

impl Ingest {
    fn as_str(self) -> &'static str {
        match self {
            Ingest::Pending => "pending",
            Ingest::Attempted => "attempted",
            Ingest::Done => "done",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "attempted" => Ingest::Attempted,
            "done" => Ingest::Done,
            _ => Ingest::Pending,
        }
    }
}

/// A batch of team episodes, one object in the sync log.
#[derive(Debug, Clone)]
pub struct Batch {
    pub uuid: String,
    pub key: String,
    pub pushed: bool,
}

/// A session whose learnings still have to be summarised.
#[derive(Debug, Clone)]
pub struct PendingWriteback {
    pub session_id: String,
    pub transcript: String,
    pub cwd: String,
    /// When it was last queued (RFC 3339).
    pub queued_at: String,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS episodes (
    uuid TEXT PRIMARY KEY,
    space TEXT NOT NULL,
    author TEXT NOT NULL,
    created_at TEXT NOT NULL,
    project TEXT,
    json TEXT NOT NULL,
    origin TEXT NOT NULL,
    session_id TEXT,
    ingest TEXT NOT NULL DEFAULT 'pending',
    batch TEXT
);
CREATE INDEX IF NOT EXISTS episodes_batch ON episodes(space, origin, batch);
CREATE TABLE IF NOT EXISTS batches (
    uuid TEXT PRIMARY KEY,
    key TEXT NOT NULL UNIQUE,
    pushed INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS seen_objects (
    key TEXT PRIMARY KEY,
    seen_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    transcript TEXT,
    cwd TEXT,
    state TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
);
-- Local search (see search.rs): each episode's embedding, and its text for
-- full-text matching. Filled lazily; an episode's text never changes.
CREATE TABLE IF NOT EXISTS vectors (
    uuid TEXT PRIMARY KEY,
    vec BLOB NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS episodes_fts USING fts5(uuid UNINDEXED, text);
";

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self> {
        let l = Self::open_raw(path)?;
        // v2: when the episode was last sent to the graph.
        let has_col: bool = l
            .conn
            .prepare("SELECT ingest_at FROM episodes LIMIT 0")
            .is_ok();
        if !has_col {
            l.conn
                .execute_batch("ALTER TABLE episodes ADD COLUMN ingest_at TEXT")?;
        }
        Ok(l)
    }

    fn open_raw(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn =
            Connection::open(path).with_context(|| format!("open ledger {}", path.display()))?;
        // Hooks and the background worker may touch it at the same time.
        conn.busy_timeout(Duration::from_secs(5))?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(crate::research::SCHEMA)?;
        conn.execute_batch(crate::learnlog::SCHEMA)?;
        conn.execute_batch(crate::maintain::SCHEMA)?;
        conn.execute_batch(crate::knowledge::SCHEMA)?;
        conn.execute_batch(crate::projects::SCHEMA)?;
        Ok(Self { conn })
    }

    /// Store an episode unless its UUID is already known. Returns whether it was new.
    pub fn insert(&self, e: &Episode, origin: Origin, session_id: Option<&str>) -> Result<bool> {
        // A deleted learning stays deleted, whoever sends it again.
        if crate::forget::keeps_out(self, e)? {
            return Ok(false);
        }
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO episodes (uuid, space, author, created_at, project, json, origin, session_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                e.uuid,
                e.space.as_str(),
                e.author,
                e.created_at,
                e.project,
                serde_json::to_string(e)?,
                match origin {
                    Origin::Local => "local",
                    Origin::Pulled => "pulled",
                },
                session_id,
            ],
        )?;
        if n == 1 {
            // And in the learning log, where what happens to it is recorded.
            crate::learnlog::learned_episode(self, e)?;
        }
        Ok(n == 1)
    }

    /// Replace a stored episode with a newer copy of itself (same UUID), say
    /// once it has been signed for sharing.
    pub fn update(&self, e: &Episode) -> Result<()> {
        self.conn.execute(
            "UPDATE episodes SET json = ?2 WHERE uuid = ?1",
            params![e.uuid, serde_json::to_string(e)?],
        )?;
        Ok(())
    }

    /// Team episodes recorded on this machine, oldest first.
    pub fn local_team(&self) -> Result<Vec<Episode>> {
        self.episodes_where(
            "space = 'team' AND origin = 'local' ORDER BY created_at",
            [],
        )
    }

    pub fn get(&self, uuid: &str) -> Result<Option<Episode>> {
        Ok(self.episodes_where("uuid = ?1", [uuid])?.pop())
    }

    /// Episodes not yet in the search index.
    pub fn unindexed(&self) -> Result<Vec<Episode>> {
        self.episodes_where(
            "uuid NOT IN (SELECT uuid FROM vectors) ORDER BY created_at",
            [],
        )
    }

    /// Add an episode to the search index.
    pub fn index(&self, e: &Episode, vec: &[f32]) -> Result<()> {
        let blob: Vec<u8> = vec.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.conn.execute(
            "INSERT OR REPLACE INTO vectors (uuid, vec) VALUES (?1, ?2)",
            params![e.uuid, blob],
        )?;
        self.conn
            .execute("DELETE FROM episodes_fts WHERE uuid = ?1", [&e.uuid])?;
        self.conn.execute(
            "INSERT INTO episodes_fts (uuid, text) VALUES (?1, ?2)",
            params![e.uuid, e.full_text()],
        )?;
        Ok(())
    }

    /// Every indexed episode's embedding.
    pub fn vectors(&self) -> Result<Vec<(String, Vec<f32>)>> {
        let mut stmt = self.conn.prepare("SELECT uuid, vec FROM vectors")?;
        let rows = stmt.query_map([], |r| {
            let blob: Vec<u8> = r.get(1)?;
            Ok((
                r.get::<_, String>(0)?,
                blob.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect(),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Full-text matches for any of the query's words, best first (UUIDs).
    pub fn fts(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        self.fts_joined(query, " OR ", limit)
    }

    /// Learnings that contain every word of `query` (an exact name or ID, say).
    pub fn fts_all(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        self.fts_joined(query, " AND ", limit)
    }

    fn fts_joined(&self, query: &str, join: &str, limit: usize) -> Result<Vec<String>> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|t| t.len() > 1)
            .map(|t| format!("\"{t}\""))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT uuid FROM episodes_fts WHERE episodes_fts MATCH ?1 ORDER BY bm25(episodes_fts) LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![terms.join(join), limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// For the modules that keep their own tables here (`research`, `maintain`).
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn contains(&self, uuid: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM episodes WHERE uuid = ?1", [uuid], |_| Ok(()))
            .optional()?
            .is_some())
    }

    fn episodes_where(&self, sql_where: &str, args: impl rusqlite::Params) -> Result<Vec<Episode>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT json FROM episodes WHERE {sql_where}"))?;
        let rows = stmt.query_map(args, |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows {
            out.push(serde_json::from_str(&json?)?);
        }
        Ok(out)
    }

    /// Episodes not yet confirmed in the graph, with their state and when
    /// they were last sent.
    pub fn to_ingest(&self) -> Result<Vec<(Episode, Ingest, Option<String>)>> {
        let mut stmt =
            self.conn.prepare("SELECT json, ingest, ingest_at FROM episodes WHERE ingest != 'done' ORDER BY created_at")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (json, state, at) = row?;
            out.push((serde_json::from_str(&json)?, Ingest::parse(&state), at));
        }
        Ok(out)
    }

    /// Set the ingestion state; `Attempted` also stamps the send time.
    pub fn set_ingest(&self, uuid: &str, state: Ingest) -> Result<()> {
        if state == Ingest::Attempted {
            self.conn.execute(
                "UPDATE episodes SET ingest = ?2, ingest_at = ?3 WHERE uuid = ?1",
                params![uuid, state.as_str(), now()],
            )?;
        } else {
            self.conn.execute(
                "UPDATE episodes SET ingest = ?2 WHERE uuid = ?1",
                params![uuid, state.as_str()],
            )?;
        }
        Ok(())
    }

    /// Team episodes recorded here that are not in any batch yet. Private
    /// episodes are never returned: this query is the only way into a batch.
    pub fn unbatched_team(&self) -> Result<Vec<Episode>> {
        self.episodes_where(
            "space = 'team' AND origin = 'local' AND batch IS NULL ORDER BY created_at",
            [],
        )
    }

    /// Record a batch and assign episodes to it, atomically.
    pub fn create_batch(
        &mut self,
        batch_uuid: &str,
        key: &str,
        episodes: &[Episode],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO batches (uuid, key, pushed, created_at) VALUES (?1, ?2, 0, ?3)",
            params![batch_uuid, key, now()],
        )?;
        for e in episodes {
            tx.execute(
                "UPDATE episodes SET batch = ?2 WHERE uuid = ?1 AND space = 'team'",
                params![e.uuid, batch_uuid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending_batches(&self) -> Result<Vec<Batch>> {
        let mut stmt = self
            .conn
            .prepare("SELECT uuid, key FROM batches WHERE pushed = 0 ORDER BY created_at")?;
        let rows = stmt.query_map([], |r| {
            Ok(Batch {
                uuid: r.get(0)?,
                key: r.get(1)?,
                pushed: false,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn batch_episodes(&self, batch_uuid: &str) -> Result<Vec<Episode>> {
        self.episodes_where("batch = ?1 ORDER BY created_at", [batch_uuid])
    }

    pub fn mark_pushed(&self, batch_uuid: &str) -> Result<()> {
        let key: String = self.conn.query_row(
            "UPDATE batches SET pushed = 1 WHERE uuid = ?1 RETURNING key",
            [batch_uuid],
            |r| r.get(0),
        )?;
        // Our own object: never download it again.
        self.mark_seen(&key)
    }

    pub fn is_seen(&self, key: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM seen_objects WHERE key = ?1", [key], |_| {
                Ok(())
            })
            .optional()?
            .is_some())
    }

    pub fn mark_seen(&self, key: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO seen_objects (key, seen_at) VALUES (?1, ?2)",
            params![key, now()],
        )?;
        Ok(())
    }

    pub fn seen_episode_objects(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key FROM seen_objects WHERE key LIKE '%/episodes/%' ORDER BY key")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn has_seen_anything(&self) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM seen_objects LIMIT 1", [], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Every team episode known here, oldest first (for snapshots).
    pub fn team_episodes(&self) -> Result<Vec<Episode>> {
        self.episodes_where("space = 'team' ORDER BY created_at, uuid", [])
    }

    pub fn all(&self, space: Option<Space>) -> Result<Vec<Episode>> {
        match space {
            Some(s) => self.episodes_where("space = ?1 ORDER BY created_at", [s.as_str()]),
            None => self.episodes_where("1 ORDER BY created_at", []),
        }
    }

    pub fn session_episodes(&self, session_id: &str) -> Result<Vec<Episode>> {
        self.episodes_where("session_id = ?1 ORDER BY created_at", [session_id])
    }

    /// Episodes recorded on this machine for a project since `since` (RFC 3339).
    pub fn recorded_since(&self, project: &str, since: &str) -> Result<Vec<Episode>> {
        self.episodes_where(
            "origin = 'local' AND project = ?1 AND created_at >= ?2 ORDER BY created_at",
            params![project, since],
        )
    }

    /// Learnings for a project (by any of its names: see `projects`), newest
    /// first: the offline part of recall.
    pub fn recent_for_project(&self, project: &str, limit: usize) -> Result<Vec<Episode>> {
        self.episodes_where(
            "project IS NULL OR project IN (SELECT value FROM json_each(?1)) ORDER BY created_at DESC LIMIT ?2",
            params![serde_json::to_string(&crate::projects::same(self, project)?)?, limit as i64],
        )
    }

    pub fn count(&self, space: Option<Space>) -> Result<usize> {
        let n: i64 = match space {
            Some(s) => self.conn.query_row(
                "SELECT COUNT(*) FROM episodes WHERE space = ?1",
                [s.as_str()],
                |r| r.get(0),
            )?,
            None => self
                .conn
                .query_row("SELECT COUNT(*) FROM episodes", [], |r| r.get(0))?,
        };
        Ok(n as usize)
    }

    // --- sessions (write-back) ---

    /// Queue a finished session for write-back. Already-written sessions stay done.
    pub fn queue_writeback(&self, session_id: &str, transcript: &str, cwd: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sessions (id, transcript, cwd, state, updated_at) VALUES (?1, ?2, ?3, 'pending', ?4)
             ON CONFLICT(id) DO UPDATE SET transcript = excluded.transcript, cwd = excluded.cwd,
               updated_at = excluded.updated_at WHERE sessions.state != 'done'",
            params![session_id, transcript, cwd, now()],
        )?;
        Ok(())
    }

    pub fn pending_writebacks(&self) -> Result<Vec<PendingWriteback>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, transcript, cwd, updated_at FROM sessions WHERE state = 'pending' ORDER BY updated_at",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PendingWriteback {
                session_id: r.get(0)?,
                transcript: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                cwd: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                queued_at: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn writeback_done(&self, session_id: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM sessions WHERE id = ?1 AND state = 'done'",
                [session_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn finish_writeback(&self, session_id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sessions (id, state, updated_at) VALUES (?1, 'done', ?2)
             ON CONFLICT(id) DO UPDATE SET state = 'done', updated_at = excluded.updated_at",
            params![session_id, now()],
        )?;
        Ok(())
    }

    // --- meta ---

    pub fn get_meta(&self, k: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get(0))
            .optional()?)
    }

    /// Add one to a counter kept in meta (a missing counter starts at 0).
    pub fn bump_meta(&self, k: &str) -> Result<()> {
        let n: u64 = self.get_meta(k)?.and_then(|v| v.parse().ok()).unwrap_or(0);
        self.set_meta(k, &(n + 1).to_string())
    }

    pub fn set_meta(&self, k: &str, v: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            params![k, v],
        )?;
        Ok(())
    }

    /// Set a flag once; true only for the first caller.
    pub fn first_time(&self, k: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "INSERT OR IGNORE INTO meta (k, v) VALUES (?1, ?2)",
            params![k, now()],
        )? == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("l.db")).unwrap();
        (dir, l)
    }

    #[test]
    fn inserts_are_deduped_on_uuid() {
        let (_d, l) = ledger();
        let e = Episode::new("a", Space::Team, Kind::Worked, None, "x");
        assert!(l.insert(&e, Origin::Local, Some("s1")).unwrap());
        assert!(!l.insert(&e, Origin::Pulled, None).unwrap());
        assert_eq!(l.count(None).unwrap(), 1);
        assert_eq!(l.to_ingest().unwrap().len(), 1);
        l.set_ingest(&e.uuid, Ingest::Done).unwrap();
        assert!(l.to_ingest().unwrap().is_empty());
    }

    #[test]
    fn private_episodes_never_enter_a_batch() {
        let (_d, mut l) = ledger();
        let p = Episode::new("a", Space::Private, Kind::Note, None, "secret");
        let t = Episode::new("a", Space::Team, Kind::Note, None, "shared");
        let pulled = Episode::new("b", Space::Team, Kind::Note, None, "theirs");
        l.insert(&p, Origin::Local, None).unwrap();
        l.insert(&t, Origin::Local, None).unwrap();
        l.insert(&pulled, Origin::Pulled, None).unwrap();
        let un = l.unbatched_team().unwrap();
        assert_eq!(un, vec![t.clone()]);
        // Even if asked to, a private episode is not assigned.
        l.create_batch("b1", "k1", &[t.clone(), p.clone()]).unwrap();
        assert_eq!(l.batch_episodes("b1").unwrap(), vec![t]);
        assert!(l.unbatched_team().unwrap().is_empty());
        assert_eq!(l.pending_batches().unwrap().len(), 1);
        l.mark_pushed("b1").unwrap();
        assert!(l.pending_batches().unwrap().is_empty());
        assert!(l.is_seen("k1").unwrap());
    }

    #[test]
    fn writebacks_are_done_once() {
        let (_d, l) = ledger();
        l.queue_writeback("s1", "/t", "/c").unwrap();
        assert_eq!(l.pending_writebacks().unwrap().len(), 1);
        l.finish_writeback("s1").unwrap();
        l.queue_writeback("s1", "/t", "/c").unwrap();
        assert!(l.pending_writebacks().unwrap().is_empty());
        assert!(l.writeback_done("s1").unwrap());
        assert!(l.first_time("x").unwrap());
        assert!(!l.first_time("x").unwrap());
    }

    #[test]
    fn open_and_reuse_events_survive_reopen_and_concurrent_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.db");
        {
            let l = Ledger::open(&path).unwrap();
            crate::knowledge::record_uses(&l, &["u1".into(), "u2".into()], "recall").unwrap();
        }
        // Hold an active write transaction (like background worker/sync at startup).
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let l = Ledger::open(&path).unwrap();
        let stats = crate::knowledge::reuse_event_stats(&l).unwrap();
        assert_eq!(stats.total, 1);
        writer.execute_batch("ROLLBACK;").unwrap();
    }
}
