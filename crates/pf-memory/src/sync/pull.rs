//! Pull: list the team prefix once, download batches not seen yet, keep the
//! episodes whose UUID is new. A machine that has never synced starts from
//! the newest snapshot and then fetches only the batches it does not cover.

use anyhow::Result;

use super::{Report, Worker, decode, parse_key, snapshot, team_prefix};
use crate::ledger::Origin;
use crate::{Config, Ledger};

pub fn pull(cfg: &Config, ledger: &Ledger, worker: &Worker, report: &mut Report) -> Result<()> {
    let prefix = team_prefix(cfg)?;
    let objects = worker.list_team()?;
    report.listed = objects.len();

    let snapshots: Vec<_> = objects
        .iter()
        .filter(|o| parse_key(&prefix, &o.key).is_some_and(|(k, _)| k == "snapshots"))
        .collect();
    if let Some(newest) = snapshots
        .iter()
        .max_by(|a, b| a.last_modified.cmp(&b.last_modified))
    {
        ledger.set_meta("newest_snapshot_at", &newest.last_modified)?;
        if !ledger.has_seen_anything()? && !ledger.is_seen(&newest.key)? {
            snapshot::bootstrap(ledger, worker, &newest.key, report)?;
        }
    }

    let todo: Vec<String> = objects
        .iter()
        .filter_map(|o| {
            let (kind, user) = parse_key(&prefix, &o.key)?;
            // Our own batches are already here.
            (kind == "episodes" && user != cfg.user_id).then(|| o.key.clone())
        })
        .filter(|k| !ledger.is_seen(k).unwrap_or(false))
        .collect();

    for (key, body) in worker.get(&todo)? {
        let body = body?; // offline mid-pull: the rest is fetched next session
        let author = parse_key(&prefix, &key).map(|(_, u)| u);
        let (episodes, bad) = decode(&body, author);
        for e in &episodes {
            if ledger.insert(e, Origin::Pulled, None)? {
                report.new_episodes += 1;
            } else {
                report.skipped_episodes += 1;
            }
        }
        report.skipped_episodes += bad;
        ledger.mark_seen(&key)?;
        report.downloaded_objects += 1;
    }
    Ok(())
}
