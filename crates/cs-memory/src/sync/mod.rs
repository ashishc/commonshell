//! Team sync: an append-only episode log in object storage (Cloudflare R2),
//! reached only through Worker-issued presigned URLs.
//!
//! ```text
//! team/{team}/episodes/{user}/{date}-{batch-uuid}.jsonl    one per session batch, never rewritten
//! team/{team}/snapshots/{user}/{date}-{uuid}.jsonl         periodic full copy of the team space
//! ```
//!
//! - **Pull** (session start only): one LIST of the team prefix, download the
//!   batches not seen yet (a fresh machine starts from the newest snapshot),
//!   and store episodes whose UUID is new.
//! - **Push** (session end, and any leftovers at the next start): the
//!   session's new team episodes become one new object.
//! - **Snapshot** (session end, when the newest one is older than
//!   `CS_MEMORY_SNAPSHOT_DAYS`): every team episode in one object, so a new
//!   member downloads one file instead of the whole log.
//!
//! Only `team` episodes can reach an upload: batches are built from a query
//! that selects them, and [`encode`] refuses anything else.

pub mod pull;
pub mod push;
pub mod snapshot;
pub mod worker;

use anyhow::{Result, bail};

use crate::{Config, Episode, Ledger, Space};

pub use worker::{RemoteObject, Worker};

/// When in the session a sync runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Pull (the only LIST), then push anything queued from earlier sessions.
    Start,
    /// Push this session's batch; write a snapshot when one is due.
    End,
}

#[derive(Debug, Default)]
pub struct Report {
    pub listed: usize,
    pub downloaded_objects: usize,
    pub new_episodes: usize,
    pub skipped_episodes: usize,
    pub bootstrapped_from: Option<String>,
    pub batched: Option<String>,
    pub pushed: Vec<String>,
    pub queued: usize,
    pub snapshot: Option<String>,
    pub errors: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut parts = vec![format!(
            "listed {} objects, downloaded {}, {} new episodes ({} already known)",
            self.listed, self.downloaded_objects, self.new_episodes, self.skipped_episodes
        )];
        if let Some(s) = &self.bootstrapped_from {
            parts.push(format!("bootstrapped from {s}"));
        }
        if !self.pushed.is_empty() {
            parts.push(format!("pushed {}", self.pushed.join(", ")));
        }
        if self.queued > 0 {
            parts.push(format!(
                "{} batch(es) queued for the next attempt",
                self.queued
            ));
        }
        if let Some(s) = &self.snapshot {
            parts.push(format!("snapshot {s}"));
        }
        for e in &self.errors {
            parts.push(format!("offline: {e}"));
        }
        parts.join("; ")
    }
}

/// Run one sync. Never fails: problems are reported and the work stays queued.
pub fn run(cfg: &Config, ledger: &mut Ledger, phase: Phase) -> Report {
    let mut report = Report::default();
    // Batching is local and always happens, so nothing is lost while offline.
    match push::batch_new(cfg, ledger) {
        Ok(b) => report.batched = b,
        Err(e) => report.errors.push(format!("batch: {e:#}")),
    }
    if !cfg.sync_enabled() {
        report.queued = ledger.pending_batches().map(|b| b.len()).unwrap_or(0);
        report.errors.push(
            "team sync not configured (CS_TEAM_ID, CS_MEMORY_WORKER_URL, CS_MEMORY_TOKEN)".into(),
        );
        return report;
    }
    let worker = match Worker::new(cfg) {
        Ok(w) => w,
        Err(e) => {
            report.errors.push(format!("{e:#}"));
            return report;
        }
    };
    if phase == Phase::Start
        && let Err(e) = pull::pull(cfg, ledger, &worker, &mut report)
    {
        report.errors.push(format!("pull: {e:#}"));
    }
    if let Err(e) = push::push_pending(cfg, ledger, &worker, &mut report) {
        report.errors.push(format!("push: {e:#}"));
    }
    if phase == Phase::End
        && let Err(e) = snapshot::maybe_write(cfg, ledger, &worker, &mut report)
    {
        report.errors.push(format!("snapshot: {e:#}"));
    }
    report.queued = ledger.pending_batches().map(|b| b.len()).unwrap_or(0);
    report
}

pub fn team_prefix(cfg: &Config) -> Result<String> {
    match &cfg.team_id {
        Some(t) => Ok(format!("team/{t}/")),
        None => bail!("CS_TEAM_ID is not set"),
    }
}

/// `{date}-{uuid}.jsonl`
pub fn object_name(uuid: &str) -> String {
    format!("{}-{uuid}.jsonl", chrono::Utc::now().format("%Y-%m-%d"))
}

/// Episodes as JSON lines. Refuses anything outside the team space.
pub fn encode(episodes: &[Episode]) -> Result<String> {
    let mut out = String::new();
    for e in episodes {
        if e.space != Space::Team {
            bail!("refusing to upload {} episode {}", e.space, e.uuid);
        }
        out.push_str(&serde_json::to_string(e)?);
        out.push('\n');
    }
    Ok(out)
}

/// Parse a downloaded batch. Lines that are not valid team episodes by the
/// object's author are dropped.
pub fn decode(body: &str, author: Option<&str>) -> (Vec<Episode>, usize) {
    let mut good = Vec::new();
    let mut bad = 0;
    for line in body.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Episode>(line) {
            Ok(e)
                if e.space == Space::Team
                    && e.validate().is_ok()
                    && author.is_none_or(|a| a == e.author) =>
            {
                good.push(e)
            }
            _ => bad += 1,
        }
    }
    (good, bad)
}

/// `team/{team}/{kind}/{user}/{file}` → (kind, user)
pub fn parse_key<'a>(prefix: &str, key: &'a str) -> Option<(&'a str, &'a str)> {
    let rest = key.strip_prefix(prefix)?;
    let mut parts = rest.splitn(3, '/');
    let (kind, user, file) = (parts.next()?, parts.next()?, parts.next()?);
    (file.ends_with(".jsonl") && !file.contains('/')).then_some((kind, user))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    #[test]
    fn private_episodes_cannot_be_encoded() {
        let t = Episode::new("a", Space::Team, Kind::Note, None, "ok");
        let p = Episode::new("a", Space::Private, Kind::Note, None, "secret");
        assert!(encode(std::slice::from_ref(&t)).is_ok());
        assert!(encode(&[t, p]).is_err());
    }

    #[test]
    fn decode_drops_forged_and_private_lines() {
        let good = Episode::new("bob", Space::Team, Kind::Note, None, "ok");
        let forged = Episode::new("mallory", Space::Team, Kind::Note, None, "x");
        let private = Episode::new("bob", Space::Private, Kind::Note, None, "x");
        let body = [&good, &forged, &private]
            .iter()
            .map(|e| serde_json::to_string(e).unwrap())
            .collect::<Vec<_>>();
        let (eps, bad) = decode(&format!("{}\nnot json\n", body.join("\n")), Some("bob"));
        assert_eq!(eps, vec![good]);
        assert_eq!(bad, 3);
    }

    #[test]
    fn keys_parse() {
        let p = "team/acme/";
        assert_eq!(
            parse_key(p, "team/acme/episodes/bob/2026-11-08-x.jsonl"),
            Some(("episodes", "bob"))
        );
        assert_eq!(parse_key(p, "team/other/episodes/bob/x.jsonl"), None);
        assert_eq!(parse_key(p, "team/acme/episodes/bob/a/b.jsonl"), None);
    }
}
