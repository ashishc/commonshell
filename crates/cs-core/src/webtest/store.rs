//! Test run history.

use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::{RunOutcome, VisualVerdict};
use crate::store::Store;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestRun {
    pub id: String,
    pub url: String,
    pub verify: String,
    pub name: String,
    /// "pass" or "fail".
    pub status: String,
    /// The .side file that was run, or where a generated test was saved.
    pub side_path: Option<PathBuf>,
    pub task_id: Option<String>,
    pub outcome: RunOutcome,
    pub visual: Option<VisualVerdict>,
    pub episode_id: i64,
    pub created_at: DateTime<Utc>,
}

fn from_row(r: &Row<'_>) -> rusqlite::Result<TestRun> {
    let json = |i: usize| -> rusqlite::Result<String> { r.get(i) };
    let bad = |i: usize, e: serde_json::Error| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, e.into())
    };
    Ok(TestRun {
        id: r.get(0)?,
        url: r.get(1)?,
        verify: r.get(2)?,
        name: r.get(3)?,
        status: r.get(4)?,
        side_path: r.get::<_, Option<String>>(5)?.map(PathBuf::from),
        task_id: r.get(6)?,
        outcome: serde_json::from_str(&json(7)?).map_err(|e| bad(7, e))?,
        visual: r.get::<_, Option<String>>(8)?.map(|v| serde_json::from_str(&v)).transpose().map_err(|e| bad(8, e))?,
        episode_id: r.get(9)?,
        created_at: r.get(10)?,
    })
}

const COLS: &str = "id, url, verify, name, status, side_path, task_id, outcome, visual, episode_id, created_at";

impl Store {
    pub fn record_test_run(&mut self, run: &TestRun) -> Result<()> {
        self.conn.execute(
            &format!("INSERT INTO test_runs ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
            params![
                run.id,
                run.url,
                run.verify,
                run.name,
                run.status,
                run.side_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                run.task_id,
                serde_json::to_string(&run.outcome)?,
                run.visual.as_ref().map(serde_json::to_string).transpose()?,
                run.episode_id,
                run.created_at
            ],
        )?;
        Ok(())
    }

    pub fn test_runs(&self, limit: usize) -> Result<Vec<TestRun>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {COLS} FROM test_runs ORDER BY created_at DESC, rowid DESC LIMIT ?1"))?;
        Ok(stmt.query_map([limit as i64], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn test_run(&self, id: &str) -> Result<TestRun> {
        self.conn
            .query_row(&format!("SELECT {COLS} FROM test_runs WHERE id = ?1"), [id], from_row)
            .optional()?
            .with_context(|| format!("no test run with id {id:?}"))
    }
}
