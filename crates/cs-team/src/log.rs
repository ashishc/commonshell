//! The member log: who is in a team and with which role, as an append-only
//! set of entries, each signed by the device that made it.
//!
//! Every member keeps a full copy and replays it the same way, so all copies
//! agree once they hold the same entries, whatever order they arrived in. An
//! entry only takes effect if its signer was allowed to make it at that point
//! (admins add, remove and change roles; anyone may leave), so a member who
//! edits their own copy changes nothing for anyone else.
//!
//! Order: each entry names the entries its author had seen (`after`). Replay
//! follows that order, and breaks ties between entries made without knowing
//! of each other by time, then id. Removal wins: anything a member signed
//! without knowing of their removal is ignored, so a removed admin can't undo
//! it by backdating changes.
//!
//! Rules that keep a team usable: it always has an admin (the last one can't
//! be removed, demoted or leave while others remain), and an invite works
//! once.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Invites, removes and changes roles.
    Admin,
    /// Reads and shares learnings.
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Member => "member",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "admin" => Ok(Role::Admin),
            "member" | "user" => Ok(Role::Member),
            other => bail!("unknown role `{other}` (use admin or member)"),
        }
    }
}

/// An admin's signed permission for one person to join, carried in an
/// invite link. Whoever holds it can join once, through any member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub team: String,
    /// Random; each grant can be used once.
    pub invite: String,
    pub role: Role,
    /// RFC 3339, UTC.
    pub expires_at: String,
    /// The admin who signed it.
    pub by: String,
    pub sig: String,
}

impl Grant {
    pub fn new(key: &SecretKey, team: &str, role: Role, expires_at: String) -> Self {
        let mut g = Self {
            team: team.to_string(),
            invite: uuid::Uuid::new_v4().to_string(),
            role,
            expires_at,
            by: key.public().to_string(),
            sig: String::new(),
        };
        g.sig = sign(key, &g.signed_bytes());
        g
    }

    /// Signed under the name from before the rename, which teammates on older
    /// versions check; a signature under the new name is accepted too.
    fn signed_bytes(&self) -> Vec<u8> {
        self.signed_bytes_in(cs_core::legacy::TEAM_GRANT_CONTEXT)
    }

    fn signed_bytes_in(&self, context: &str) -> Vec<u8> {
        serde_json::to_vec(&(
            context,
            &self.team,
            &self.invite,
            self.role,
            &self.expires_at,
            &self.by,
        ))
        .expect("grant serializes")
    }

    pub fn verify(&self) -> bool {
        verify_any(&self.by, &[self.signed_bytes(), self.signed_bytes_in("commonshell-team-grant-v1")], &self.sig)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// The first entry: its id is the team's id, its signer the first admin.
    Create {
        name: String,
        member_name: String,
    },
    /// Signed by the person joining, with the admin's grant.
    Join {
        grant: Grant,
        member_name: String,
    },
    Remove {
        member: String,
    },
    SetRole {
        member: String,
        role: Role,
    },
    Rename {
        name: String,
    },
    Leave,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub team: String,
    pub id: String,
    /// RFC 3339, UTC. Only breaks ties; see the module docs.
    pub at: String,
    /// Device key of the signer.
    pub by: String,
    /// Entries the signer had seen (the log's heads when it was made).
    pub after: Vec<String>,
    #[serde(flatten)]
    pub op: Op,
    pub sig: String,
}

impl Entry {
    /// Signed under the name from before the rename, which teammates on older
    /// versions check; a signature under the new name is accepted too.
    fn signed_bytes(&self) -> Vec<u8> {
        self.signed_bytes_in(cs_core::legacy::TEAM_ENTRY_CONTEXT)
    }

    fn signed_bytes_in(&self, context: &str) -> Vec<u8> {
        serde_json::to_vec(&(
            context,
            &self.team,
            &self.id,
            &self.at,
            &self.by,
            &self.after,
            &self.op,
        ))
        .expect("entry serializes")
    }

    pub fn verify(&self) -> bool {
        verify_any(&self.by, &[self.signed_bytes(), self.signed_bytes_in("commonshell-team-entry-v1")], &self.sig)
    }
}

/// A member as the log has them, including people who left or were removed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub joined_at: String,
    /// When they left or were removed. A removed member may rejoin with a new invite.
    pub removed_at: Option<String>,
}

/// The log replayed: the team as it stands.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct State {
    pub name: String,
    pub members: Vec<Member>,
    /// Entries that took effect.
    #[serde(skip)]
    pub applied: HashSet<String>,
    /// Entries that didn't, and why.
    #[serde(skip)]
    pub rejected: HashMap<String, String>,
}

impl State {
    /// Present (not left or removed).
    pub fn current(&self, id: &str) -> Option<&Member> {
        self.members
            .iter()
            .find(|m| m.id == id && m.removed_at.is_none())
    }

    pub fn is_admin(&self, id: &str) -> bool {
        self.current(id).is_some_and(|m| m.role == Role::Admin)
    }

    /// Was in the team at some point: their shared learnings stay valid.
    pub fn ever(&self, id: &str) -> Option<&Member> {
        self.members.iter().rev().find(|m| m.id == id)
    }

    pub fn present(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|m| m.removed_at.is_none())
    }

    fn admins(&self) -> usize {
        self.present().filter(|m| m.role == Role::Admin).count()
    }

    fn member_mut(&mut self, id: &str) -> Option<&mut Member> {
        self.members
            .iter_mut()
            .find(|m| m.id == id && m.removed_at.is_none())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Log {
    pub team: String,
    pub entries: Vec<Entry>,
}

impl Log {
    /// A new team with `key`'s device as its first admin.
    pub fn create(key: &SecretKey, team_name: &str, member_name: &str) -> Self {
        let mut e = Entry {
            team: String::new(),
            id: uuid::Uuid::new_v4().to_string(),
            at: now(),
            by: key.public().to_string(),
            after: Vec::new(),
            op: Op::Create {
                name: team_name.trim().to_string(),
                member_name: member_name.trim().to_string(),
            },
            sig: String::new(),
        };
        e.team = e.id.clone();
        e.sig = sign(key, &e.signed_bytes());
        Self {
            team: e.team.clone(),
            entries: vec![e],
        }
    }

    /// Entries no other entry has seen yet.
    pub fn heads(&self) -> Vec<String> {
        let seen: HashSet<&str> = self
            .entries
            .iter()
            .flat_map(|e| e.after.iter().map(String::as_str))
            .collect();
        let mut heads: Vec<String> = self
            .entries
            .iter()
            .filter(|e| !seen.contains(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect();
        heads.sort();
        heads
    }

    /// Sign `op` as `key`'s device and add it, if the rules allow it now.
    pub fn append(&mut self, key: &SecretKey, op: Op) -> Result<Entry> {
        let mut e = Entry {
            team: self.team.clone(),
            id: uuid::Uuid::new_v4().to_string(),
            at: now(),
            by: key.public().to_string(),
            after: self.heads(),
            op,
            sig: String::new(),
        };
        e.sig = sign(key, &e.signed_bytes());
        self.entries.push(e.clone());
        let state = self.state();
        if !state.applied.contains(&e.id) {
            self.entries.pop();
            let why = state.rejected.get(&e.id).cloned().unwrap_or_default();
            bail!("{why}");
        }
        Ok(e)
    }

    /// Add entries from another member's copy: those for this team with a
    /// good signature whose `after` entries are known. Returns how many were new.
    pub fn merge(&mut self, entries: impl IntoIterator<Item = Entry>) -> usize {
        let mut known: HashSet<String> = self.entries.iter().map(|e| e.id.clone()).collect();
        let mut pending: Vec<Entry> = entries
            .into_iter()
            .filter(|e| e.team == self.team && !known.contains(&e.id) && e.verify())
            .collect();
        let mut added = 0;
        loop {
            let before = pending.len();
            pending.retain(|e| {
                if known.contains(&e.id) {
                    return false;
                }
                if e.after.iter().all(|a| known.contains(a)) {
                    known.insert(e.id.clone());
                    self.entries.push(e.clone());
                    added += 1;
                    false
                } else {
                    true
                }
            });
            if pending.is_empty() || pending.len() == before {
                return added;
            }
        }
    }

    /// Replay the log. Deterministic: the same entries give the same team.
    pub fn state(&self) -> State {
        let order = self.order();
        let ancestors = self.ancestors(&order);
        // Removal wins: find the removals that take effect, then replay again
        // ignoring what removed members signed without knowing. A few rounds
        // settle it; every copy runs the same rounds, so they agree regardless.
        let mut blocked = Blocked::new();
        let mut state = State::default();
        for _ in 0..4 {
            let (s, removals) = self.replay(&order, &ancestors, &blocked);
            state = s;
            if removals == blocked {
                break;
            }
            blocked = removals;
        }
        state
    }

    /// Topological order of the entries; ties by time, then id.
    fn order(&self) -> Vec<&Entry> {
        let by_id: HashMap<&str, &Entry> =
            self.entries.iter().map(|e| (e.id.as_str(), e)).collect();
        let mut waiting: HashMap<&str, usize> = HashMap::new();
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for e in &self.entries {
            let parents: Vec<&str> = e
                .after
                .iter()
                .map(String::as_str)
                .filter(|a| by_id.contains_key(a))
                .collect();
            waiting.insert(e.id.as_str(), parents.len());
            for p in parents {
                children.entry(p).or_default().push(e.id.as_str());
            }
        }
        let mut ready: BTreeSet<(&str, &str)> = self
            .entries
            .iter()
            .filter(|e| waiting[e.id.as_str()] == 0)
            .map(|e| (e.at.as_str(), e.id.as_str()))
            .collect();
        let mut out = Vec::with_capacity(self.entries.len());
        while let Some(next) = ready.pop_first() {
            let e = by_id[next.1];
            out.push(e);
            for c in children.get(e.id.as_str()).into_iter().flatten() {
                let n = waiting.get_mut(c).expect("child is known");
                *n -= 1;
                if *n == 0 {
                    ready.insert((by_id[c].at.as_str(), c));
                }
            }
        }
        out
    }

    /// For each entry, every entry it was made after (directly or not).
    fn ancestors<'a>(&self, order: &[&'a Entry]) -> HashMap<&'a str, HashSet<&'a str>> {
        let mut out: HashMap<&'a str, HashSet<&'a str>> = HashMap::new();
        for e in order {
            let mut set = HashSet::new();
            for a in &e.after {
                if let Some((k, anc)) = out.get_key_value(a.as_str()) {
                    set.insert(*k);
                    set.extend(anc.iter().copied());
                }
            }
            out.insert(e.id.as_str(), set);
        }
        out
    }

    /// One pass. `blocked` holds the removals and demotions that took effect
    /// last pass. Returns the state and this pass's.
    fn replay(
        &self,
        order: &[&Entry],
        ancestors: &HashMap<&str, HashSet<&str>>,
        blocked: &Blocked,
    ) -> (State, Blocked) {
        let mut s = State::default();
        let mut used_invites: HashSet<&str> = HashSet::new();
        let mut removals = Blocked::new();
        let concurrent =
            |a: &str, b: &str| a != b && !ancestors[a].contains(b) && !ancestors[b].contains(a);
        // Did `who` lose their place (or, with `admin_only` false, their admin
        // rights too) in an entry `e` was made without knowing of?
        let losing = |who: &str, e: &str, admin_rights: bool| {
            blocked.get(who).is_some_and(|rs| {
                rs.iter()
                    .any(|(r, removed)| (*removed || admin_rights) && concurrent(e, r))
            })
        };
        for e in order {
            let verdict = (|| -> Result<()> {
                if !e.verify() {
                    bail!("bad signature");
                }
                if losing(&e.by, &e.id, needs_admin(&e.op)) {
                    bail!("signed by someone who was losing that right at the time");
                }
                let first = s.members.is_empty() && s.name.is_empty();
                match &e.op {
                    Op::Create { name, member_name } => {
                        if !first || e.id != self.team || !e.after.is_empty() {
                            bail!("only the first entry creates the team");
                        }
                        s.name = name.clone();
                        s.members.push(Member {
                            id: e.by.clone(),
                            name: member_name.clone(),
                            role: Role::Admin,
                            joined_at: e.at.clone(),
                            removed_at: None,
                        });
                        return Ok(());
                    }
                    _ if first => bail!("the team must be created first"),
                    Op::Join { grant, member_name } => {
                        if grant.team != self.team || !grant.verify() {
                            bail!("the invite is not valid for this team");
                        }
                        if !s.is_admin(&grant.by) || losing(&grant.by, &e.id, true) {
                            bail!("the invite was made by someone who is not an admin");
                        }
                        if e.at > grant.expires_at {
                            bail!("the invite has expired");
                        }
                        if used_invites.contains(grant.invite.as_str()) {
                            bail!("the invite was already used");
                        }
                        if s.current(&e.by).is_some() {
                            bail!("already a member");
                        }
                        if member_name.trim().is_empty() {
                            bail!("a member needs a name");
                        }
                        used_invites.insert(grant.invite.as_str());
                        s.members.push(Member {
                            id: e.by.clone(),
                            name: member_name.trim().to_string(),
                            role: grant.role,
                            joined_at: e.at.clone(),
                            removed_at: None,
                        });
                    }
                    Op::Remove { member } => {
                        if !s.is_admin(&e.by) {
                            bail!("only an admin can remove members");
                        }
                        let Some(m) = s.current(member) else {
                            bail!("not a member");
                        };
                        if m.role == Role::Admin && s.admins() == 1 {
                            bail!(
                                "the last admin can't be removed; make someone else an admin first"
                            );
                        }
                        s.member_mut(member).expect("present").removed_at = Some(e.at.clone());
                        if member != &e.by {
                            removals
                                .entry(member.clone())
                                .or_default()
                                .insert((e.id.clone(), true));
                        }
                    }
                    Op::SetRole { member, role } => {
                        if !s.is_admin(&e.by) {
                            bail!("only an admin can change roles");
                        }
                        let Some(m) = s.current(member) else {
                            bail!("not a member");
                        };
                        let demoted = m.role == Role::Admin && *role == Role::Member;
                        if demoted && s.admins() == 1 {
                            bail!(
                                "the last admin can't be made a member; make someone else an admin first"
                            );
                        }
                        s.member_mut(member).expect("present").role = *role;
                        if demoted && member != &e.by {
                            removals
                                .entry(member.clone())
                                .or_default()
                                .insert((e.id.clone(), false));
                        }
                    }
                    Op::Rename { name } => {
                        if !s.is_admin(&e.by) {
                            bail!("only an admin can rename the team");
                        }
                        if name.trim().is_empty() {
                            bail!("a team needs a name");
                        }
                        s.name = name.trim().to_string();
                    }
                    Op::Leave => {
                        let Some(m) = s.current(&e.by) else {
                            bail!("not a member");
                        };
                        if m.role == Role::Admin && s.admins() == 1 && s.present().count() > 1 {
                            bail!("the last admin can't leave; make someone else an admin first");
                        }
                        s.member_mut(&e.by).expect("present").removed_at = Some(e.at.clone());
                    }
                }
                Ok(())
            })();
            match verdict {
                Ok(()) => {
                    s.applied.insert(e.id.clone());
                }
                Err(why) => {
                    s.rejected.insert(e.id.clone(), why.to_string());
                }
            }
        }
        (s, removals)
    }
}

/// Removals and demotions that took effect: member → (entry, removed rather
/// than demoted).
type Blocked = BTreeMap<String, BTreeSet<(String, bool)>>;

/// Only an admin may make this entry.
fn needs_admin(op: &Op) -> bool {
    matches!(
        op,
        Op::Remove { .. } | Op::SetRole { .. } | Op::Rename { .. }
    )
}

pub(crate) fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub(crate) fn sign(key: &SecretKey, bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(key.sign(bytes).to_bytes())
}

pub(crate) fn verify(by: &str, bytes: &[u8], sig: &str) -> bool {
    let Ok(key) = by.parse::<PublicKey>() else {
        return false;
    };
    let Ok(raw) = URL_SAFE_NO_PAD.decode(sig) else {
        return false;
    };
    let Ok(sig) = Signature::try_from(raw.as_slice()) else {
        return false;
    };
    key.verify(bytes, &sig).is_ok()
}

/// [`verify`] for a signature that may be over any of `accepted` (the bytes
/// under the names from before and after the rename).
pub(crate) fn verify_any(by: &str, accepted: &[Vec<u8>], sig: &str) -> bool {
    accepted.iter().any(|bytes| verify(by, bytes, sig))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SecretKey {
        SecretKey::generate()
    }

    fn id(k: &SecretKey) -> String {
        k.public().to_string()
    }

    /// Older teammates check signatures under the names from before the
    /// rename, so those are signed; a later release signing under the new
    /// names is accepted too, and nothing else is.
    #[test]
    fn signatures_under_either_name_verify() {
        let alice = key();
        let mut grant = Grant::new(&alice, "t", Role::Member, in_a_day());
        assert!(verify(&grant.by, &grant.signed_bytes_in(cs_core::legacy::TEAM_GRANT_CONTEXT), &grant.sig));
        grant.sig = sign(&alice, &grant.signed_bytes_in("commonshell-team-grant-v1"));
        assert!(grant.verify());
        grant.sig = sign(&alice, &grant.signed_bytes_in("other-v1"));
        assert!(!grant.verify());

        let log = Log::create(&alice, "Payments", "Alice");
        let mut entry = log.entries[0].clone();
        assert!(entry.verify());
        entry.sig = sign(&alice, &entry.signed_bytes_in("commonshell-team-entry-v1"));
        assert!(entry.verify());
        entry.sig = sign(&alice, &entry.signed_bytes_in("other-v1"));
        assert!(!entry.verify());
    }

    fn in_a_day() -> String {
        (chrono::Utc::now() + chrono::Duration::days(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    /// `admin` invites `who` as `role`, and `who` joins.
    fn join(log: &mut Log, admin: &SecretKey, who: &SecretKey, name: &str, role: Role) {
        let grant = Grant::new(admin, &log.team, role, in_a_day());
        log.append(
            who,
            Op::Join {
                grant,
                member_name: name.into(),
            },
        )
        .unwrap();
    }

    #[test]
    fn create_invite_join_and_roles() {
        let (alice, bob, carol) = (key(), key(), key());
        let mut log = Log::create(&alice, "Payments", "Alice");
        let s = log.state();
        assert_eq!(s.name, "Payments");
        assert!(s.is_admin(&id(&alice)));

        join(&mut log, &alice, &bob, "Bob", Role::Member);
        let s = log.state();
        assert_eq!(s.current(&id(&bob)).unwrap().role, Role::Member);
        assert_eq!(s.current(&id(&bob)).unwrap().name, "Bob");

        // A member can't invite, remove, change roles or rename.
        let bobs_grant = Grant::new(&bob, &log.team, Role::Member, in_a_day());
        let err = log
            .append(
                &carol,
                Op::Join {
                    grant: bobs_grant,
                    member_name: "Carol".into(),
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("not an admin"), "{err}");
        assert!(log.append(&bob, Op::Remove { member: id(&alice) }).is_err());
        assert!(
            log.append(
                &bob,
                Op::SetRole {
                    member: id(&bob),
                    role: Role::Admin
                }
            )
            .is_err()
        );
        assert!(
            log.append(
                &bob,
                Op::Rename {
                    name: "Mine".into()
                }
            )
            .is_err()
        );

        // An admin can.
        log.append(
            &alice,
            Op::SetRole {
                member: id(&bob),
                role: Role::Admin,
            },
        )
        .unwrap();
        assert!(log.state().is_admin(&id(&bob)));
        log.append(
            &bob,
            Op::Rename {
                name: "Payments EU".into(),
            },
        )
        .unwrap();
        assert_eq!(log.state().name, "Payments EU");
        join(&mut log, &bob, &carol, "Carol", Role::Member);
        log.append(&alice, Op::Remove { member: id(&carol) })
            .unwrap();
        let s = log.state();
        assert!(s.current(&id(&carol)).is_none());
        assert_eq!(s.ever(&id(&carol)).unwrap().name, "Carol");
    }

    #[test]
    fn invites_work_once_and_expire() {
        let (alice, bob, carol, dan) = (key(), key(), key(), key());
        let mut log = Log::create(&alice, "T", "Alice");
        let grant = Grant::new(&alice, &log.team, Role::Member, in_a_day());
        log.append(
            &bob,
            Op::Join {
                grant: grant.clone(),
                member_name: "Bob".into(),
            },
        )
        .unwrap();
        let err = log
            .append(
                &carol,
                Op::Join {
                    grant,
                    member_name: "Carol".into(),
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("already used"), "{err}");

        let old = Grant::new(
            &alice,
            &log.team,
            Role::Member,
            "2020-01-01T00:00:00Z".into(),
        );
        let err = log
            .append(
                &dan,
                Op::Join {
                    grant: old,
                    member_name: "Dan".into(),
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("expired"), "{err}");

        // A grant can't be edited to give a higher role.
        let mut forged = Grant::new(&alice, &log.team, Role::Member, in_a_day());
        forged.role = Role::Admin;
        assert!(
            log.append(
                &dan,
                Op::Join {
                    grant: forged,
                    member_name: "Dan".into()
                }
            )
            .is_err()
        );

        // Nor used for another team.
        let other = Log::create(&alice, "Other", "Alice");
        let foreign = Grant::new(&alice, &other.team, Role::Member, in_a_day());
        assert!(
            log.append(
                &dan,
                Op::Join {
                    grant: foreign,
                    member_name: "Dan".into()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn there_is_always_an_admin() {
        let (alice, bob) = (key(), key());
        let mut log = Log::create(&alice, "T", "Alice");
        join(&mut log, &alice, &bob, "Bob", Role::Member);
        assert!(
            log.append(&alice, Op::Remove { member: id(&alice) })
                .is_err()
        );
        assert!(
            log.append(
                &alice,
                Op::SetRole {
                    member: id(&alice),
                    role: Role::Member
                }
            )
            .is_err()
        );
        assert!(log.append(&alice, Op::Leave).is_err());
        // A member may leave; then the admin is alone and may leave too.
        log.append(&bob, Op::Leave).unwrap();
        log.append(&alice, Op::Leave).unwrap();
        assert_eq!(log.state().present().count(), 0);
    }

    #[test]
    fn copies_agree_whatever_order_entries_arrive_in() {
        let (alice, bob, carol) = (key(), key(), key());
        let mut a = Log::create(&alice, "T", "Alice");
        join(&mut a, &alice, &bob, "Bob", Role::Admin);
        join(&mut a, &bob, &carol, "Carol", Role::Member);
        a.append(&alice, Op::Rename { name: "T2".into() }).unwrap();

        let mut reversed = Log {
            team: a.team.clone(),
            entries: vec![a.entries[0].clone()],
        };
        let rest: Vec<Entry> = a.entries[1..].iter().rev().cloned().collect();
        assert_eq!(reversed.merge(rest), 3);
        assert_eq!(reversed.state(), a.state());
        // Merging again adds nothing.
        assert_eq!(reversed.merge(a.entries.clone()), 0);
    }

    #[test]
    fn forged_or_foreign_entries_are_dropped() {
        let (alice, mallory) = (key(), key());
        let mut log = Log::create(&alice, "T", "Alice");
        let mut copy = log.clone();
        copy.append(
            &alice,
            Op::Rename {
                name: "Real".into(),
            },
        )
        .unwrap();
        let mut forged = copy.entries[1].clone();
        forged.op = Op::Rename {
            name: "Fake".into(),
        };
        assert_eq!(log.merge([forged]), 0, "bad signature");

        // Mallory signs a removal of Alice with her own key: kept, but it does nothing.
        let mut m = Log {
            team: log.team.clone(),
            entries: log.entries.clone(),
        };
        m.entries.push(Entry {
            team: log.team.clone(),
            id: "x".into(),
            at: now(),
            by: id(&mallory),
            after: log.heads(),
            op: Op::SetRole {
                member: id(&mallory),
                role: Role::Admin,
            },
            sig: String::new(),
        });
        let e = m.entries.last_mut().unwrap();
        e.sig = sign(&mallory, &e.signed_bytes());
        assert_eq!(log.merge(m.entries.clone()), 1);
        assert!(log.state().current(&id(&mallory)).is_none());
        assert!(log.state().rejected["x"].contains("only an admin"));
    }

    #[test]
    fn removal_wins_over_what_the_removed_admin_did_meanwhile() {
        let (alice, bob, carol, dan) = (key(), key(), key(), key());
        let mut base = Log::create(&alice, "T", "Alice");
        join(&mut base, &alice, &bob, "Bob", Role::Admin);
        join(&mut base, &alice, &carol, "Carol", Role::Member);

        // Offline, Alice removes Bob while Bob (not knowing) removes Carol
        // and invites Dan, and backdates it all to look earlier.
        let mut on_alice = base.clone();
        on_alice
            .append(&alice, Op::Remove { member: id(&bob) })
            .unwrap();
        let mut on_bob = base.clone();
        on_bob
            .append(&bob, Op::Remove { member: id(&carol) })
            .unwrap();
        join(&mut on_bob, &bob, &dan, "Dan", Role::Member);
        for e in on_bob.entries.iter_mut().skip(base.entries.len()) {
            e.at = "2000-01-01T00:00:00Z".into();
            e.sig = sign(
                if e.by == id(&bob) { &bob } else { &dan },
                &e.signed_bytes(),
            );
        }

        let mut merged_a = on_alice.clone();
        merged_a.merge(on_bob.entries.clone());
        let mut merged_b = on_bob.clone();
        merged_b.merge(on_alice.entries.clone());
        let (sa, sb) = (merged_a.state(), merged_b.state());
        assert_eq!(sa, sb, "both copies agree");
        assert!(sa.current(&id(&bob)).is_none(), "Bob is out");
        assert!(
            sa.current(&id(&carol)).is_some(),
            "Bob's removal of Carol is ignored"
        );
        assert!(sa.current(&id(&dan)).is_none(), "and so is his invite");
    }

    #[test]
    fn two_admins_removing_each_other_leaves_one() {
        let (alice, bob) = (key(), key());
        let mut base = Log::create(&alice, "T", "Alice");
        join(&mut base, &alice, &bob, "Bob", Role::Admin);
        let mut a = base.clone();
        a.append(&alice, Op::Remove { member: id(&bob) }).unwrap();
        let mut b = base.clone();
        b.append(&bob, Op::Remove { member: id(&alice) }).unwrap();
        a.merge(b.entries.clone());
        b.merge(a.entries.clone());
        let (sa, sb) = (a.state(), b.state());
        assert_eq!(sa, sb);
        assert_eq!(sa.present().count(), 1);
        assert_eq!(sa.present().filter(|m| m.role == Role::Admin).count(), 1);
    }

    #[test]
    fn a_removed_member_can_rejoin_with_a_new_invite() {
        let (alice, bob) = (key(), key());
        let mut log = Log::create(&alice, "T", "Alice");
        join(&mut log, &alice, &bob, "Bob", Role::Member);
        log.append(&alice, Op::Remove { member: id(&bob) }).unwrap();
        assert!(log.append(&bob, Op::Leave).is_err(), "no longer a member");
        join(&mut log, &alice, &bob, "Bob", Role::Member);
        assert!(log.state().current(&id(&bob)).is_some());
        log.append(&bob, Op::Leave).unwrap();
    }

    #[test]
    fn entries_round_trip_as_json() {
        let (alice, bob) = (key(), key());
        let mut log = Log::create(&alice, "T", "Alice");
        join(&mut log, &alice, &bob, "Bob", Role::Member);
        let back: Log = serde_json::from_str(&serde_json::to_string(&log).unwrap()).unwrap();
        assert_eq!(back, log);
        assert!(back.entries.iter().all(Entry::verify));
        assert_eq!(back.state(), log.state());
    }
}
