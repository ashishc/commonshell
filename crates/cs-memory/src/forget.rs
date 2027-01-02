//! Deleting a learning. This is the one place where the learning log
//! drops something: the episode's text leaves the ledger, the search index,
//! its embedding and its `learned` event. Only a tombstone is left (a
//! `deleted` event: the episode's UUID, no text), so a sync can't bring it back.
//!
//! Anyone can delete any learning from their own machine. A team learning
//! leaves the team too when its author (the device that signed it) or a
//! team admin deletes it: `cs-team` signs the tombstone and sends it to peers,
//! and each peer checks the signature and who signed before deleting its copy.

use anyhow::{Result, bail};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::learnlog::{self, Body, Scope};
use crate::{Episode, Ledger, Space};

/// A team member's signed word that a team learning is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deletion {
    pub uuid: String,
    pub team: String,
    /// RFC 3339, UTC.
    pub at: String,
    /// The device key that signed it.
    pub by: String,
    pub sig: String,
}

impl Deletion {
    /// What is signed.
    pub fn signed_bytes(team: &str, uuid: &str, at: &str) -> Vec<u8> {
        format!("commonshell-team-delete-v1\n{team}\n{uuid}\n{at}").into_bytes()
    }

    pub fn bytes(&self) -> Vec<u8> {
        Self::signed_bytes(&self.team, &self.uuid, &self.at)
    }
}

/// A tombstone as the log keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tombstone {
    pub uuid: String,
    /// The team the learning was shared with, if it was.
    pub team: Option<String>,
    /// The device that signed the learning, if it was shared.
    pub author_by: Option<String>,
    /// Signed for the team (made here, or received from a peer).
    pub signed: Option<Deletion>,
}

/// What a deletion did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// It was only ever on this machine.
    ThisMachine,
    /// Shared with a team: the next sync removes it there if this device
    /// signed it or is a team admin (checked by `cs-team`). `mine`: recorded
    /// on this machine.
    Team { team: String, mine: bool },
}

impl Reach {
    /// What happened, for the person who deleted it.
    pub fn describe(&self, e: &Episode) -> String {
        match self {
            Reach::ThisMachine => "Deleted. It was only on this machine.".into(),
            Reach::Team { mine: true, .. } => {
                "Deleted here. It was shared with your team: the next team sync removes it from your teammates too."
                    .into()
            }
            Reach::Team { mine: false, .. } => format!(
                "Deleted from this machine; it won't come back. {} shared it, so teammates keep their copies \
                 unless you are a team admin (then the next team sync removes it from everyone).",
                e.author
            ),
        }
    }
}

/// The full ID of a learning, from its ID or the start of it (at least 8
/// characters, as `cs memory episodes` shows them).
pub fn resolve(ledger: &Ledger, id: &str) -> Result<String> {
    let id = id.trim();
    if ledger.get(id)?.is_some() {
        return Ok(id.to_string());
    }
    if id.len() < 8 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        bail!("no learning with id {id}");
    }
    let mut stmt = ledger.conn().prepare("SELECT uuid FROM episodes WHERE uuid LIKE ?1 || '%' LIMIT 2")?;
    let found: Vec<String> = stmt.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => bail!("no learning with id {id}"),
        _ => bail!("more than one learning starts with {id}: give more of the id"),
    }
}

/// Delete a learning (episode UUID) from this machine, leaving a tombstone.
pub fn delete(ledger: &Ledger, uuid: &str) -> Result<(Episode, Reach)> {
    let uuid = &resolve(ledger, uuid)?;
    let Some(e) = ledger.get(uuid)? else { bail!("no learning with id {uuid}") };
    let mine: bool =
        ledger.conn().query_row("SELECT origin = 'local' FROM episodes WHERE uuid = ?1", [uuid], |r| r.get(0))?;
    remove(ledger, &e)?;
    record(ledger, uuid, e.team.clone(), e.by.clone(), None)?;
    let reach = match (&e.space, &e.team, &e.sig) {
        (Space::Team, Some(t), Some(_)) => Reach::Team { team: t.clone(), mine },
        _ => Reach::ThisMachine,
    };
    Ok((e, reach))
}

/// Apply a deletion a peer sent, already checked by the caller: delete the
/// local copy (if any) and keep the signed tombstone, to pass on.
pub fn apply(ledger: &Ledger, d: &Deletion) -> Result<bool> {
    if tombstones(ledger)?.iter().any(|t| t.signed.as_ref() == Some(d)) {
        return Ok(false);
    }
    let local = ledger.get(&d.uuid)?;
    if let Some(e) = &local {
        remove(ledger, e)?;
    }
    record(ledger, &d.uuid, Some(d.team.clone()), local.and_then(|e| e.by), Some(d.clone()))?;
    Ok(true)
}

/// Keep a deletion signed here for the team.
pub fn sign_for_team(ledger: &Ledger, t: &Tombstone, d: Deletion) -> Result<()> {
    record(ledger, &t.uuid, t.team.clone(), t.author_by.clone(), Some(d))
}

/// Every tombstone, oldest first.
pub fn tombstones(ledger: &Ledger) -> Result<Vec<Tombstone>> {
    let mut stmt = ledger.conn().prepare("SELECT json FROM events WHERE type = 'deleted' ORDER BY at, id")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for json in rows {
        if let Ok(ev) = serde_json::from_str::<learnlog::Event>(&json?)
            && let Body::Deleted { episode, team, author_by, signed, .. } = ev.body
        {
            out.push(Tombstone { uuid: episode, team, author_by, signed });
        }
    }
    Ok(out)
}

/// Whether an episode arriving by sync must stay out: deleted here, or by a
/// signed deletion from the device that signed the episode. (Deletions by a
/// team admin are checked by `cs-team`, which knows the roles.)
pub fn keeps_out(ledger: &Ledger, e: &Episode) -> Result<bool> {
    let mut stmt = ledger.conn().prepare("SELECT json FROM events WHERE type = 'deleted' AND ref = ?1")?;
    let rows = stmt.query_map([&e.uuid], |r| r.get::<_, String>(0))?;
    for json in rows {
        let Ok(ev) = serde_json::from_str::<learnlog::Event>(&json?) else { continue };
        if let Body::Deleted { signed, .. } = ev.body {
            match signed {
                None => return Ok(true),
                Some(d) if e.by.as_deref() == Some(d.by.as_str()) => return Ok(true),
                Some(_) => {}
            }
        }
    }
    Ok(false)
}

fn record(
    ledger: &Ledger,
    uuid: &str,
    team: Option<String>,
    author_by: Option<String>,
    signed: Option<Deletion>,
) -> Result<()> {
    // Tombstones stay on this machine in the log; teams get them signed, from cs-team.
    learnlog::append(
        ledger,
        Scope::Project,
        Body::Deleted { learning: uuid.to_string(), episode: uuid.to_string(), team, author_by, signed },
    )?;
    Ok(())
}

/// Drop the episode's text everywhere it is kept on this machine.
fn remove(ledger: &Ledger, e: &Episode) -> Result<()> {
    let c = ledger.conn();
    let learning = learnlog::learning_of_episode(ledger, &e.uuid)?;
    c.execute("DELETE FROM episodes WHERE uuid = ?1", [&e.uuid])?;
    c.execute("DELETE FROM episodes_fts WHERE uuid = ?1", [&e.uuid])?;
    c.execute("DELETE FROM vectors WHERE uuid = ?1", [&e.uuid])?;
    c.execute("DELETE FROM episode_meta WHERE uuid = ?1", [&e.uuid])?;
    c.execute("DELETE FROM episode_uses WHERE uuid = ?1", [&e.uuid])?;
    c.execute("DELETE FROM events WHERE ref = ?1 AND type = 'learned'", [&e.uuid])?;
    if let Some(l) = learning {
        c.execute("DELETE FROM learning_vecs WHERE learning = ?1", params![l])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Origin;
    use crate::{Kind, Space};

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let d = tempfile::tempdir().unwrap();
        let l = Ledger::open(&d.path().join("ledger.db")).unwrap();
        (d, l)
    }

    #[test]
    fn deleting_removes_the_text_and_keeps_it_out() {
        let (_d, l) = ledger();
        let e = Episode::new("alice", Space::Private, Kind::Worked, Some("p".into()), "run tests with nextest");
        assert!(l.insert(&e, Origin::Local, None).unwrap());
        let (gone, reach) = delete(&l, &e.uuid).unwrap();
        assert_eq!(gone.uuid, e.uuid);
        assert_eq!(reach, Reach::ThisMachine);
        assert!(l.get(&e.uuid).unwrap().is_none());
        assert!(learnlog::learning_of_episode(&l, &e.uuid).unwrap().is_none());
        let n: i64 =
            l.conn().query_row("SELECT count(*) FROM events WHERE json LIKE '%nextest%'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "no copy of the text is left in the log");
        // A sync bringing it back is refused.
        assert!(!l.insert(&e, Origin::Pulled, None).unwrap());
        assert!(delete(&l, &e.uuid).is_err());
    }

    #[test]
    fn ids_can_be_shortened_while_unambiguous() {
        let (_d, l) = ledger();
        let e = Episode::new("alice", Space::Private, Kind::Note, None, "x");
        l.insert(&e, Origin::Local, None).unwrap();
        assert_eq!(resolve(&l, &e.uuid[..8]).unwrap(), e.uuid);
        assert!(resolve(&l, &e.uuid[..4]).is_err());
        assert!(resolve(&l, "%%%%%%%%").is_err());
        let (_, reach) = delete(&l, &e.uuid[..8]).unwrap();
        assert_eq!(reach, Reach::ThisMachine);
    }

    #[test]
    fn a_signed_deletion_keeps_out_only_what_its_signer_signed() {
        let (_d, l) = ledger();
        let mut e = Episode::new("bob", Space::Team, Kind::Worked, None, "deploy with wrangler");
        e.team = Some("t".into());
        e.by = Some("bob-device".into());
        e.sig = Some("s".into());
        let d = |by: &str| Deletion {
            uuid: e.uuid.clone(),
            team: "t".into(),
            at: "x".into(),
            by: by.into(),
            sig: "s".into(),
        };
        assert!(apply(&l, &d("mallory-device")).unwrap());
        assert!(!apply(&l, &d("mallory-device")).unwrap(), "the same deletion is kept once");
        assert!(!keeps_out(&l, &e).unwrap());
        apply(&l, &d("bob-device")).unwrap();
        assert!(keeps_out(&l, &e).unwrap());
        assert!(!l.insert(&e, Origin::Pulled, None).unwrap());
    }
}
