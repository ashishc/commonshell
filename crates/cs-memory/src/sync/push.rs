//! Push: new team episodes → one batch object per session, uploaded once.
//!
//! A batch is fixed when it is created (its file in the outbox is the queue
//! entry), so a retry uploads the same bytes to the same key.

use anyhow::{Context, Result};

use super::{Report, Worker, encode, object_name, team_prefix};
use crate::{Config, Ledger};

/// Gather unbatched team episodes into a new batch file. Local only.
pub fn batch_new(cfg: &Config, ledger: &mut Ledger) -> Result<Option<String>> {
    // A learning that holds a secret is never uploaded (see `secrets`).
    let episodes: Vec<_> = ledger
        .unbatched_team()?
        .into_iter()
        .filter(|e| match crate::secrets::find(&e.full_text()) {
            Some(kind) => {
                crate::hooks::log(cfg, &format!("not shared: team learning {} looks like it holds a {kind}", e.uuid));
                let _ = ledger.bump_meta("shares_refused");
                false
            }
            None => true,
        })
        .collect();
    if episodes.is_empty() {
        return Ok(None);
    }
    let batch = uuid::Uuid::new_v4().to_string();
    let name = object_name(&batch);
    // The key needs a team; without one the batch is keyed later by its name.
    let key = match team_prefix(cfg) {
        Ok(p) => format!("{p}episodes/{}/{name}", cfg.user_id),
        Err(_) => format!("unsynced/{name}"),
    };
    let body = encode(&episodes)?;
    let dir = cfg.outbox_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(&name), body)?;
    ledger.create_batch(&batch, &key, &episodes)?;
    Ok(Some(key))
}

/// Upload every batch not pushed yet. Stops at the first failure (offline).
pub fn push_pending(
    cfg: &Config,
    ledger: &Ledger,
    worker: &Worker,
    report: &mut Report,
) -> Result<()> {
    for b in ledger.pending_batches()? {
        let name = b.key.rsplit('/').next().unwrap_or_default().to_string();
        let path = cfg.outbox_dir().join(&name);
        let body = match std::fs::read_to_string(&path) {
            Ok(body) => body,
            // Outbox file lost: rebuild it from the ledger (same episodes).
            Err(_) => encode(&ledger.batch_episodes(&b.uuid)?)?,
        };
        let key = worker
            .put("episodes", &name, &body)
            .with_context(|| format!("batch {name}"))?;
        ledger.mark_pushed(&b.uuid)?;
        let _ = std::fs::remove_file(&path);
        report.pushed.push(key);
    }
    Ok(())
}
