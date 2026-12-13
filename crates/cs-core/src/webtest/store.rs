//! Test run history.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::{RunOutcome, VisualVerdict};
use crate::store::Store;

/// Recorded `.side` test run counts from `test_runs`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SideRunStats {
    /// Total recorded runs that executed a `.side` test (non-empty `side_path`).
    pub total: u64,
    /// `.side` test runs by local day (`YYYY-MM-DD`).
    pub by_day: BTreeMap<String, u64>,
}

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

    /// Count recorded `.side` test runs (all-time and per local day) from `test_runs`.
    pub fn side_run_stats(&self) -> Result<SideRunStats> {
        let mut stmt = self
            .conn
            .prepare("SELECT created_at FROM test_runs WHERE side_path IS NOT NULL AND TRIM(side_path) != ''")?;
        let rows = stmt.query_map([], |r| r.get::<_, DateTime<Utc>>(0))?;
        let mut stats = SideRunStats::default();
        for row in rows {
            let at = row?;
            stats.total += 1;
            let day = at.with_timezone(&Local).format("%Y-%m-%d").to_string();
            *stats.by_day.entry(day).or_default() += 1;
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learn::{EpisodeKind, EpisodeOutcome, NewEpisode};

    fn dummy_run(store: &mut Store, id: &str, status: &str, side_path: Option<&str>, at: DateTime<Utc>) -> TestRun {
        let ep = store
            .record_episode(&NewEpisode {
                kind: EpisodeKind::WebTest,
                goal_id: None,
                task_id: None,
                outcome: EpisodeOutcome::Pass,
                summary: format!("run {id}"),
                embed_text: String::new(),
                details: serde_json::json!({}),
                duration_secs: None,
                patterns_used: Vec::new(),
            })
            .unwrap();
        TestRun {
            id: id.into(),
            url: "https://example.test".into(),
            verify: "check".into(),
            name: format!("test-{id}"),
            status: status.into(),
            side_path: side_path.map(PathBuf::from),
            task_id: None,
            outcome: RunOutcome {
                passed: status == "pass",
                steps: Vec::new(),
                console_errors: Vec::new(),
                network_failures: Vec::new(),
                screenshots: Vec::new(),
                final_url: String::new(),
                title: String::new(),
                log: Vec::new(),
            },
            visual: None,
            episode_id: ep,
            created_at: at,
        }
    }

    #[test]
    fn side_run_stats_counts_only_runs_with_non_empty_side_path() {
        let mut store = Store::open_in_memory().unwrap();
        let day1: DateTime<Utc> = "2026-12-10T18:00:00Z".parse().unwrap();
        let day2: DateTime<Utc> = "2026-12-12T18:00:00Z".parse().unwrap();

        let r1 = dummy_run(&mut store, "r1", "pass", Some("tests/a.side"), day1);
        let r2 = dummy_run(&mut store, "r2", "fail", Some("tests/b.side"), day2);
        let r3 = dummy_run(&mut store, "r3", "pass", Some("tests/c.side"), day2);
        let r4 = dummy_run(&mut store, "r4", "pass", None, day2);
        let r5 = dummy_run(&mut store, "r5", "pass", Some("   "), day2);
        for r in [&r1, &r2, &r3, &r4, &r5] {
            store.record_test_run(r).unwrap();
        }

        let stats = store.side_run_stats().unwrap();
        assert_eq!(stats.total, 3);
        let d1 = day1.with_timezone(&Local).format("%Y-%m-%d").to_string();
        let d2 = day2.with_timezone(&Local).format("%Y-%m-%d").to_string();
        assert_eq!(stats.by_day.get(&d1), Some(&1));
        assert_eq!(stats.by_day.get(&d2), Some(&2));
    }
}
