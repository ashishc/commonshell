//! The library on this machine (SQLite): collections and their files, the
//! chunks and embeddings of every indexed file (keyed by content hash, so a
//! file shared by several collections is indexed once), a full-text index
//! over chunk text, and what is known to be in the bucket already.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::chunk::Chunk;
use crate::{FileEntry, Manifest};

pub struct Store {
    conn: Connection,
}

/// How a blob's index stands on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexState {
    /// Chunks are stored here.
    Indexed,
    /// Binary or too large: never indexed.
    NotIndexable,
}

#[derive(Debug, Clone, Serialize)]
pub struct CollectionInfo {
    pub id: String,
    pub title: String,
    pub author: String,
    pub updated_at: String,
    pub files: usize,
    pub bytes: u64,
    /// Folder it was added from, on this machine.
    pub source: Option<String>,
    /// Local changes not uploaded yet.
    pub pending: bool,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS collections (
    id TEXT PRIMARY KEY,
    manifest TEXT NOT NULL,
    source TEXT,
    pending INTEGER NOT NULL DEFAULT 0,
    version_key TEXT
);
CREATE TABLE IF NOT EXISTS files (
    collection TEXT NOT NULL,
    path TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size INTEGER NOT NULL,
    PRIMARY KEY (collection, path)
);
CREATE INDEX IF NOT EXISTS files_sha ON files(sha256);
CREATE TABLE IF NOT EXISTS indexed (
    sha256 TEXT PRIMARY KEY,
    state TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS chunks (
    id INTEGER PRIMARY KEY,
    sha256 TEXT NOT NULL,
    n INTEGER NOT NULL,
    start_line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    text TEXT NOT NULL,
    emb BLOB NOT NULL,
    UNIQUE (sha256, n)
);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(text, content='chunks', content_rowid='id');
CREATE TABLE IF NOT EXISTS uploaded (
    key TEXT PRIMARY KEY
);
CREATE TABLE IF NOT EXISTS seen_versions (
    key TEXT PRIMARY KEY
);
";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    // --- collections ---

    /// Record a collection version and its file list (replacing the old one).
    pub fn put_collection(
        &mut self,
        m: &Manifest,
        source: Option<&str>,
        pending: bool,
        version_key: Option<&str>,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM files WHERE collection = ?1", [&m.collection])?;
        // A removal stays as a hidden tombstone, so it can be passed on to
        // teammates and an older copy from one of them can't bring it back.
        {
            tx.execute(
                "INSERT INTO collections (id, manifest, source, pending, version_key) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET manifest = excluded.manifest,
                   source = COALESCE(excluded.source, collections.source),
                   pending = excluded.pending, version_key = COALESCE(excluded.version_key, collections.version_key)",
                params![m.collection, serde_json::to_string(m)?, source, pending as i64, version_key],
            )?;
            for f in &m.files {
                tx.execute(
                    "INSERT OR REPLACE INTO files (collection, path, sha256, size) VALUES (?1, ?2, ?3, ?4)",
                    params![m.collection, f.path, f.sha256, f.size as i64],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// A live (not removed) collection.
    pub fn manifest(&self, id: &str) -> Result<Option<Manifest>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT manifest FROM collections WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let m: Option<Manifest> = json.map(|j| serde_json::from_str(&j)).transpose()?;
        Ok(m.filter(|m| !m.deleted))
    }

    pub fn pending_collections(&self) -> Result<Vec<Manifest>> {
        let mut stmt = self
            .conn
            .prepare("SELECT manifest FROM collections WHERE pending = 1 ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for j in rows {
            out.push(serde_json::from_str(&j?)?);
        }
        Ok(out)
    }

    pub fn mark_pushed(&self, m: &Manifest, version_key: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE collections SET pending = 0, version_key = ?2 WHERE id = ?1",
            params![m.collection, version_key],
        )?;
        self.mark_seen(version_key)
    }

    /// The current version of every collection, removals included.
    pub fn all_manifests(&self) -> Result<Vec<Manifest>> {
        let mut stmt = self
            .conn
            .prepare("SELECT manifest FROM collections ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for j in rows {
            out.push(serde_json::from_str(&j?)?);
        }
        Ok(out)
    }

    /// Any version of `id`, a removal included.
    pub fn any_manifest(&self, id: &str) -> Result<Option<Manifest>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT manifest FROM collections WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(json.map(|j| serde_json::from_str(&j)).transpose()?)
    }

    pub fn collections(&self) -> Result<Vec<CollectionInfo>> {
        let mut stmt = self
            .conn
            .prepare("SELECT manifest, source, pending FROM collections ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (json, source, pending) = row?;
            let m: Manifest = serde_json::from_str(&json)?;
            if m.deleted {
                continue;
            }
            out.push(CollectionInfo {
                bytes: m.files.iter().map(|f| f.size).sum(),
                files: m.files.len(),
                id: m.collection,
                title: m.title,
                author: m.author,
                updated_at: m.created_at,
                source,
                pending: pending == 1,
            });
        }
        Ok(out)
    }

    pub fn file(&self, collection: &str, path: &str) -> Result<Option<FileEntry>> {
        Ok(self
            .conn
            .query_row(
                "SELECT f.path, f.sha256, f.size, i.state FROM files f LEFT JOIN indexed i ON i.sha256 = f.sha256
                 WHERE f.collection = ?1 AND f.path = ?2",
                params![collection, path],
                |r| {
                    Ok(FileEntry {
                        path: r.get(0)?,
                        sha256: r.get(1)?,
                        size: r.get::<_, i64>(2)? as u64,
                        indexed: r.get::<_, Option<String>>(3)?.as_deref() == Some("indexed"),
                    })
                },
            )
            .optional()?)
    }

    /// Files whose path contains `needle` (case-insensitive).
    pub fn files_matching(
        &self,
        needle: &str,
        collection: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT collection, path, sha256 FROM files WHERE path LIKE ?1 ESCAPE '\\' AND (?2 IS NULL OR collection = ?2)
             ORDER BY length(path) LIMIT ?3",
        )?;
        let pat = format!(
            "%{}%",
            needle
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let rows = stmt.query_map(params![pat, collection, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Where a blob appears: (collection, path).
    pub fn locations(&self, sha: &str, collection: Option<&str>) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT collection, path FROM files WHERE sha256 = ?1 AND (?2 IS NULL OR collection = ?2) ORDER BY collection, path",
        )?;
        let rows = stmt.query_map(params![sha, collection], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // --- index ---

    pub fn index_state(&self, sha: &str) -> Result<Option<IndexState>> {
        let s: Option<String> = self
            .conn
            .query_row("SELECT state FROM indexed WHERE sha256 = ?1", [sha], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(s.map(|s| {
            if s == "indexed" {
                IndexState::Indexed
            } else {
                IndexState::NotIndexable
            }
        }))
    }

    pub fn set_not_indexable(&self, sha: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO indexed (sha256, state) VALUES (?1, 'none')",
            [sha],
        )?;
        Ok(())
    }

    /// Store a blob's chunks with their (unit) embeddings, once per blob.
    pub fn put_chunks(&mut self, sha: &str, chunks: &[(Chunk, Vec<f32>)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let fresh = tx.execute(
            "INSERT OR IGNORE INTO indexed (sha256, state) VALUES (?1, 'indexed')",
            [sha],
        )? == 1;
        if fresh {
            for (c, emb) in chunks {
                tx.execute(
                    "INSERT OR IGNORE INTO chunks (sha256, n, start_line, end_line, text, emb) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![sha, c.n as i64, c.start as i64, c.end as i64, c.text, cs_core::embed::to_blob(emb)],
                )?;
                let id = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO chunks_fts (rowid, text) VALUES (?1, ?2)",
                    params![id, c.text],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn chunks_of(&self, sha: &str) -> Result<Vec<(Chunk, Vec<f32>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT n, start_line, end_line, text, emb FROM chunks WHERE sha256 = ?1 ORDER BY n",
        )?;
        let rows = stmt.query_map([sha], |r| {
            Ok((
                Chunk {
                    n: r.get::<_, i64>(0)? as usize,
                    start: r.get::<_, i64>(1)? as usize,
                    end: r.get::<_, i64>(2)? as usize,
                    text: r.get(3)?,
                },
                from_blob(&r.get::<_, Vec<u8>>(4)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every chunk embedding of files in live collections: (chunk id, sha, embedding).
    pub fn all_embeddings(&self, collection: Option<&str>) -> Result<Vec<(i64, String, Vec<f32>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.sha256, c.emb FROM chunks c
             WHERE EXISTS (SELECT 1 FROM files f WHERE f.sha256 = c.sha256 AND (?1 IS NULL OR f.collection = ?1))",
        )?;
        let rows = stmt.query_map(params![collection], |r| {
            Ok((r.get(0)?, r.get(1)?, from_blob(&r.get::<_, Vec<u8>>(2)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Full-text matches, best first: (chunk id, sha).
    pub fn fts(&self, query: &str, limit: usize) -> Result<Vec<(i64, String)>> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|t| t.len() > 1)
            .map(|t| format!("\"{t}\""))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.sha256 FROM chunks_fts JOIN chunks c ON c.id = chunks_fts.rowid
             WHERE chunks_fts MATCH ?1 ORDER BY bm25(chunks_fts) LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![terms.join(" OR "), limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn chunk(&self, id: i64) -> Result<(String, Chunk)> {
        Ok(self.conn.query_row(
            "SELECT sha256, n, start_line, end_line, text FROM chunks WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    Chunk {
                        n: r.get::<_, i64>(1)? as usize,
                        start: r.get::<_, i64>(2)? as usize,
                        end: r.get::<_, i64>(3)? as usize,
                        text: r.get(4)?,
                    },
                ))
            },
        )?)
    }

    pub fn chunk_count(&self) -> Result<usize> {
        Ok(self
            .conn
            .query_row(
                // Chunks of files still in a collection (not of removed ones).
                "SELECT COUNT(*) FROM chunks WHERE sha256 IN (SELECT sha256 FROM files)",
                [],
                |r| r.get::<_, i64>(0),
            )?
            as usize)
    }

    // --- remote state ---

    pub fn is_uploaded(&self, key: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM uploaded WHERE key = ?1", [key], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn mark_uploaded(&self, key: &str) -> Result<()> {
        self.conn
            .execute("INSERT OR IGNORE INTO uploaded (key) VALUES (?1)", [key])?;
        Ok(())
    }

    pub fn is_seen(&self, key: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM seen_versions WHERE key = ?1", [key], |_| {
                Ok(())
            })
            .optional()?
            .is_some())
    }

    pub fn mark_seen(&self, key: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO seen_versions (key) VALUES (?1)",
            [key],
        )?;
        Ok(())
    }
}

fn from_blob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}
