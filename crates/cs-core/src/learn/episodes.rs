//! Episode log.

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{OptionalExtension, Row, params};

use super::{Episode, NewEpisode};
use crate::embed::{self, to_blob};
use crate::store::{Store, parse_col};

const COLS: &str = "e.id, e.kind, e.goal_id, e.task_id, e.outcome, e.summary, e.details, e.duration_secs, \
                    e.patterns_used, e.reflected_at, e.created_at";

/// Past tasks at least this similar count as "similar" for duration comparisons.
const SIMILAR_TASK: f64 = 0.6;

fn from_row(r: &Row<'_>) -> rusqlite::Result<Episode> {
    let details: String = r.get(6)?;
    let used: String = r.get(8)?;
    Ok(Episode {
        id: r.get(0)?,
        kind: parse_col(r, 1)?,
        goal_id: r.get(2)?,
        task_id: r.get(3)?,
        outcome: parse_col(r, 4)?,
        summary: r.get(5)?,
        details: serde_json::from_str(&details).unwrap_or_default(),
        duration_secs: r.get(7)?,
        patterns_used: serde_json::from_str(&used).unwrap_or_default(),
        reflected_at: r.get(9)?,
        created_at: r.get(10)?,
    })
}

impl Store {
    pub fn record_episode(&mut self, e: &NewEpisode) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO episodes (kind, goal_id, task_id, outcome, summary, details, duration_secs, patterns_used, created_at, embed_text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                e.kind.as_str(),
                e.goal_id,
                e.task_id,
                e.outcome.as_str(),
                e.summary,
                e.details.to_string(),
                e.duration_secs,
                serde_json::to_string(&e.patterns_used)?,
                Utc::now(),
                e.embed_text
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        let vector = embed::embed(&e.embed_text)?;
        self.conn
            .execute("INSERT INTO episode_vec (rowid, embedding) VALUES (?1, ?2)", params![id, to_blob(&vector)])?;
        Ok(id)
    }

    pub fn episode(&self, id: i64) -> Result<Episode> {
        self.conn
            .query_row(&format!("SELECT {COLS} FROM episodes e WHERE e.id = ?1"), [id], from_row)
            .optional()?
            .with_context(|| format!("no episode {id}"))
    }

    pub fn episodes(&self, limit: usize) -> Result<Vec<Episode>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {COLS} FROM episodes e ORDER BY e.id DESC LIMIT ?1"))?;
        Ok(stmt.query_map([limit as i64], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn unreflected_episodes(&self) -> Result<Vec<Episode>> {
        let mut stmt =
            self.conn.prepare(&format!("SELECT {COLS} FROM episodes e WHERE e.reflected_at IS NULL ORDER BY e.id"))?;
        Ok(stmt.query_map([], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_reflected(&mut self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE episodes SET reflected_at = ?2 WHERE id = ?1", params![id, Utc::now()])?;
        Ok(())
    }

    /// Durations (seconds) of past passed tasks similar to `vector`.
    pub fn similar_task_durations(&self, vector: &[f32]) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.duration_secs
             FROM (SELECT rowid, distance FROM episode_vec WHERE embedding MATCH ?1 AND k = 20) v
             JOIN episodes e ON e.id = v.rowid
             WHERE e.kind = 'task' AND e.outcome = 'pass' AND e.duration_secs IS NOT NULL AND v.distance <= ?2",
        )?;
        Ok(stmt
            .query_map(params![to_blob(vector), 1.0 - SIMILAR_TASK], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
