//! Snapshots: the whole team space in one object, so a new machine can
//! bootstrap with one download instead of replaying the log.
//!
//! First line is a header naming the batches the snapshot covers; then one
//! team episode per line. Bootstrapping stores the episodes and marks the
//! covered batches as seen, so only newer batches are downloaded after it.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{Report, Worker, decode, encode, object_name};
use crate::ledger::Origin;
use crate::{Config, Ledger};

#[derive(Debug, Serialize, Deserialize)]
pub struct Header {
    pub version: u32,
    pub team: String,
    pub author: String,
    pub created_at: String,
    /// Batch keys whose episodes are all included.
    pub covers: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct HeaderLine {
    snapshot: Header,
}

pub fn build(cfg: &Config, ledger: &Ledger) -> Result<String> {
    let header = Header {
        version: 1,
        team: cfg.team_id.clone().context("PF_TEAM_ID is not set")?,
        author: cfg.user_id.clone(),
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        covers: ledger.seen_episode_objects()?,
    };
    let mut out = serde_json::to_string(&HeaderLine { snapshot: header })?;
    out.push('\n');
    out.push_str(&encode(&ledger.team_episodes()?)?);
    Ok(out)
}

/// Write a snapshot if the newest one (by anyone) is older than the interval.
pub fn maybe_write(
    cfg: &Config,
    ledger: &Ledger,
    worker: &Worker,
    report: &mut Report,
) -> Result<()> {
    if ledger.count(Some(crate::Space::Team))? == 0 {
        return Ok(());
    }
    let newest = [
        ledger.get_meta("newest_snapshot_at")?,
        ledger.get_meta("own_snapshot_at")?,
    ]
    .into_iter()
    .flatten()
    .filter_map(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
    .max();
    let due = newest.is_none_or(|t| {
        chrono::Utc::now().signed_duration_since(t)
            >= chrono::Duration::days(cfg.snapshot_every_days)
    });
    if due {
        report.snapshot = Some(write(cfg, ledger, worker)?);
    }
    Ok(())
}

pub fn write(cfg: &Config, ledger: &Ledger, worker: &Worker) -> Result<String> {
    let body = build(cfg, ledger)?;
    let key = worker.put(
        "snapshots",
        &object_name(&uuid::Uuid::new_v4().to_string()),
        &body,
    )?;
    ledger.set_meta("own_snapshot_at", &chrono::Utc::now().to_rfc3339())?;
    ledger.mark_seen(&key)?;
    Ok(key)
}

/// Load a snapshot into an empty ledger.
pub fn bootstrap(ledger: &Ledger, worker: &Worker, key: &str, report: &mut Report) -> Result<()> {
    let (_, body) = worker
        .get(&[key.to_string()])?
        .pop()
        .context("no snapshot body")?;
    let body = body?;
    let (first, rest) = body.split_once('\n').unwrap_or((&body, ""));
    let header: HeaderLine = serde_json::from_str(first).context("bad snapshot header")?;
    let (episodes, bad) = decode(rest, None);
    for e in &episodes {
        if ledger.insert(e, Origin::Pulled, None)? {
            report.new_episodes += 1;
        } else {
            report.skipped_episodes += 1;
        }
    }
    report.skipped_episodes += bad;
    for k in &header.snapshot.covers {
        ledger.mark_seen(k)?;
    }
    ledger.mark_seen(key)?;
    report.downloaded_objects += 1;
    report.bootstrapped_from = Some(key.to_string());
    Ok(())
}
