//! Which private learnings go to the team on their own, with team sync
//! (`cs-team`): everything learned on a project. Personal tasks stay, and so
//! does what holds a secret or was recorded as private on purpose.

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use sha2::{Digest, Sha256};

use crate::learnlog::{Body, Learning, Scope};
use crate::ledger::Origin;
use crate::{Episode, Ledger, Space};

/// The copy of `e` to share with the team, or why it stays private. `home` is
/// the home folder's name, which is also the "project" of work done there.
pub fn draft(e: &Episode, home: Option<&str>) -> std::result::Result<Episode, &'static str> {
    let project = e.project.as_deref().filter(|p| !personal_task(p, home)).ok_or("from a personal task, not a project")?;
    let mut out = Episode::new(&e.author, Space::Team, e.kind, Some(project.to_string()), &hide_homes(&e.text));
    // Always the same for the same learning: sharing it twice is sharing it once.
    let id: [u8; 32] = Sha256::digest(format!("shared:{}", e.uuid)).into();
    out.uuid = uuid::Builder::from_random_bytes(id[..16].try_into().expect("16 bytes")).into_uuid().to_string();
    out.created_at = e.created_at.clone();
    out.why = e.why.as_deref().map(hide_homes);
    out.instead = e.instead.as_deref().map(hide_homes);
    out.agent = e.agent.clone();
    if crate::secrets::find(&out.full_text()).is_some() {
        return Err("may hold a secret");
    }
    Ok(out)
}

/// What sharing the private learnings already kept would do.
#[derive(Default)]
pub struct Plan {
    /// Each learning to share: the private one, and the copy teammates get.
    pub share: Vec<(Episode, Episode)>,
    /// How many stay private, by reason.
    pub keep: BTreeMap<&'static str, usize>,
}

/// Remember, before recording it, that a learning is private on purpose, so
/// that [`plan`] leaves it alone.
pub fn keep_private(ledger: &Ledger, text: &str) -> Result<()> {
    ledger.set_meta(&private_key(text), "1")
}

fn private_key(text: &str) -> String {
    let hash: String = Sha256::digest(text.trim()).iter().map(|b| format!("{b:02x}")).collect();
    format!("keep_private:{hash}")
}

/// Go through the private learnings still in use. `names` is the name to share
/// a project under, by folder name; with `only`, other projects stay. Changes nothing.
pub fn plan(ledger: &Ledger, home: Option<&str>, names: &BTreeMap<String, String>, only: bool) -> Result<Plan> {
    let replaced: HashSet<String> = crate::learnlog::states(ledger)?
        .into_values()
        .filter(|s| !s.current())
        .filter_map(|s| match s.learning() {
            Learning::Episode(e) => Some(e.uuid.clone()),
            _ => None,
        })
        .collect();
    let mut shared: HashSet<String> = ledger.all(Some(Space::Team))?.iter().map(Episode::full_text).collect();
    let mut out = Plan::default();
    for e in ledger.all(Some(Space::Private))? {
        let name = e.project.as_ref().and_then(|p| names.get(p));
        let kept = if replaced.contains(&e.uuid) {
            "replaced by a newer learning"
        } else if ledger.get_meta(&private_key(&e.text))?.is_some()
            || ledger.get_meta(&format!("keep_private:{}", e.uuid))?.is_some()
        {
            "recorded as private on purpose"
        } else {
            match draft(&e, home) {
                Ok(_) if only && name.is_none() => "from a project nobody else in this team works on",
                Ok(mut d) if shared.insert(d.full_text()) => {
                    d.project = name.cloned().or(d.project);
                    out.share.push((e, d));
                    continue;
                }
                Ok(_) => "already shared",
                Err(why) => why,
            }
        };
        *out.keep.entry(kept).or_default() += 1;
    }
    Ok(out)
}

/// Keep the copies as team learnings (the next team sync sends them) in place
/// of the private ones, with the trust those have earned here.
pub fn apply(ledger: &Ledger, share: &[(Episode, Episode)], team: &str) -> Result<()> {
    if share.is_empty() {
        return Ok(());
    }
    let states = crate::learnlog::states(ledger)?;
    for (old, new) in share {
        let mut new = new.clone();
        new.team = Some(team.to_string());
        ledger.insert(&new, Origin::Local, None)?;
        crate::writeback::supersede(ledger, &old.uuid, &new, "shared with the team")?;
        let learning = crate::learnlog::learned_episode(ledger, &new)?;
        let was = crate::learnlog::learning_of_episode(ledger, &old.uuid)?.and_then(|id| states.get(&id));
        for (at, grade, signal, _) in was.map(|s| s.grades.as_slice()).unwrap_or_default() {
            let body = Body::Graded { learning: learning.clone(), grade: *grade, signal: signal.clone(), session: None };
            crate::learnlog::append_at(ledger, at, Scope::Project, body)?;
        }
    }
    Ok(())
}

/// Work done in the home folder, or in an agent task's own folder (24 hex digits).
fn personal_task(project: &str, home: Option<&str>) -> bool {
    (project.len() == 24 && project.chars().all(|c| c.is_ascii_hexdigit()))
        || home.is_some_and(|h| h.to_lowercase() == project.to_lowercase())
}

/// `/Users/me/code` → `~/code`, for any account, on every platform.
fn hide_homes(text: &str) -> String {
    let mut out = text.to_string();
    for root in [":\\Users\\", ":/Users/", "/Users/", "/home/"] {
        let mut from = 0;
        while let Some(i) = out[from..].find(root).map(|i| i + from) {
            let name = i + root.len();
            let end = out[name..]
                .find(|c: char| !(c.is_alphanumeric() || "._-".contains(c)))
                .map_or(out.len(), |n| n + name);
            // The drive letter goes too.
            let start = match root.starts_with(':') {
                true => out[..i].char_indices().next_back().filter(|(_, c)| c.is_ascii_alphabetic()).map_or(i, |(n, _)| n),
                false => i,
            };
            if end == name || &out[name..end] == "Shared" {
                from = end;
                continue;
            }
            out.replace_range(start..end, "~");
            from = start + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::learnlog::Grade;

    const HOME: Option<&str> = Some("annlee");

    #[test]
    fn all_but_personal_tasks_and_secrets_can_be_shared() {
        let check = |project: Option<&str>, text: &str| {
            draft(&Episode::new("me", Space::Private, Kind::Decision, project.map(str::to_string), text), HOME)
        };
        for text in ["User guidance: write short commits", "The demo is on Friday", "cargo is at /Users/sam/.cargo/bin"] {
            let d = check(Some("app"), text).unwrap();
            assert_eq!((d.space, d.project.as_deref()), (Space::Team, Some("app")));
            assert!(!d.text.contains("/Users/"));
        }
        for p in [Some("annlee"), Some("AnnLee"), Some("3512ff18a1bd65d2a77efcb8"), None] {
            assert_eq!(check(p, "Run `cargo test`").unwrap_err(), "from a personal task, not a project");
        }
        assert_eq!(check(Some("app"), "DB_PASSWORD=s3cretPassw0rd make test").unwrap_err(), "may hold a secret");
    }

    #[test]
    fn a_projects_learnings_are_shared_once() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        let add = |project: &str, text: &str| {
            let e = Episode::new("me", Space::Private, Kind::Worked, Some(project.into()), text);
            l.insert(&e, Origin::Local, None).unwrap();
            crate::learnlog::learned_episode(&l, &e).unwrap()
        };
        let learning = add("app-fix", "Run `cargo test` in lib.rs");
        let body = Body::Graded { learning, grade: Grade::Correct, signal: "tests passed".into(), session: None };
        crate::learnlog::append(&l, Scope::Project, body).unwrap();
        add("side", "Run `cargo bench` in lib.rs");
        keep_private(&l, "Run `npm test`").unwrap();
        add("app-fix", "Run `npm test`");

        let names = BTreeMap::from([("app-fix".to_string(), "app".to_string())]);
        assert_eq!(plan(&l, HOME, &names, false).unwrap().share.len(), 2);
        let p = plan(&l, HOME, &names, true).unwrap();
        assert_eq!(p.share.len(), 1);
        for why in ["from a project nobody else in this team works on", "recorded as private on purpose"] {
            assert_eq!(p.keep[why], 1, "{why}");
        }
        assert_eq!(l.count(Some(Space::Team)).unwrap(), 0, "a plan changes nothing");
        apply(&l, &p.share, "t1").unwrap();
        apply(&l, &p.share, "t1").unwrap();
        let team = l.all(Some(Space::Team)).unwrap();
        assert_eq!((team.len(), team[0].team.as_deref(), team[0].project.as_deref()), (1, Some("t1"), Some("app")));
        assert!(plan(&l, HOME, &names, true).unwrap().share.is_empty());
        // Its grades came along, once.
        let id = crate::learnlog::learning_of_episode(&l, &team[0].uuid).unwrap().unwrap();
        assert_eq!(crate::learnlog::states(&l).unwrap()[&id].grades.len(), 1);
    }

    #[test]
    fn home_folders_are_hidden() {
        for (text, hidden) in [
            ("cd /Users/sam/code && ls /home/me", "cd ~/code && ls ~"),
            (r"run C:\Users\ann.lee\bin\cs.exe", r"run ~\bin\cs.exe"),
            ("open C:/Users/me/x and /Users/Shared/y", "open ~/x and /Users/Shared/y"),
            ("list /Users/ itself", "list /Users/ itself"),
            ("é:\\Users\\ann", "é~"),
        ] {
            assert_eq!(hide_homes(text), hidden);
        }
    }
}
