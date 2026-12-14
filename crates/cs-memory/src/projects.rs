//! Which git repository each project folder is a copy of, so that the same
//! project is recognised in a worktree, under another folder name, and on a
//! teammate's machine.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::params;

use crate::Ledger;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS projects (
    name TEXT NOT NULL,   -- the folder's name, as episodes carry it
    repo TEXT NOT NULL,   -- host/owner/repository
    short TEXT NOT NULL,  -- the repository's own name
    PRIMARY KEY (name, repo)
);
";

/// Note the repository of the project at `cwd`, if it has one with a remote.
pub fn saw(ledger: &Ledger, cwd: &Path) -> Result<()> {
    if let Some(repo) = repo_of(cwd) {
        let short = short(&repo).to_string();
        ledger.conn().execute(
            "INSERT OR IGNORE INTO projects (name, repo, short) VALUES (?1, ?2, ?3)",
            params![crate::project_name(cwd), repo, short],
        )?;
    }
    Ok(())
}

/// Once: note the projects of the sessions so far, from before they were noted.
pub fn backfill(ledger: &Ledger) -> Result<()> {
    if !ledger.first_time("projects_backfilled")? {
        return Ok(());
    }
    let mut stmt = ledger.conn().prepare("SELECT DISTINCT cwd FROM sessions WHERE cwd IS NOT NULL")?;
    let dirs = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    dirs.iter().try_for_each(|d| saw(ledger, Path::new(d)))
}

/// Every repository worked on here, with its folders' names.
pub fn repos(ledger: &Ledger) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut stmt = ledger.conn().prepare("SELECT repo, name FROM projects")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in rows {
        let (repo, name) = row?;
        out.entry(repo).or_default().insert(name);
    }
    Ok(out)
}

/// The names `project` goes by: its own, its repository's, and those of the
/// repository's other folders here.
pub fn same(ledger: &Ledger, project: &str) -> Result<BTreeSet<String>> {
    let mut stmt = ledger.conn().prepare(
        "SELECT b.name, b.short FROM projects a JOIN projects b ON a.repo = b.repo WHERE a.name = ?1",
    )?;
    let rows = stmt.query_map([project], |r| Ok([r.get::<_, String>(0)?, r.get::<_, String>(1)?]))?;
    let mut out = BTreeSet::from([project.to_string()]);
    for row in rows {
        out.extend(row?);
    }
    Ok(out)
}

/// `github.com/ann/app` → `app`.
pub fn short(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// The repository `cwd` is in, as `host/owner/name`: its `origin` remote.
fn repo_of(cwd: &Path) -> Option<String> {
    let git = cwd.ancestors().map(|d| d.join(".git")).find(|g| g.exists())?;
    let dir = if git.is_dir() {
        git
    } else {
        // A worktree: `.git` is a file naming its folder, which names the main one.
        let text = std::fs::read_to_string(&git).ok()?;
        let dir = git.parent()?.join(text.strip_prefix("gitdir:")?.trim());
        match std::fs::read_to_string(dir.join("commondir")) {
            Ok(common) => dir.join(common.trim()),
            Err(_) => PathBuf::from(&dir),
        }
    };
    let config = std::fs::read_to_string(dir.join("config")).ok()?;
    let mut origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            origin = line == "[remote \"origin\"]";
        } else if origin
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "url"
        {
            return normalize(v.trim());
        }
    }
    None
}

/// The same for every way to write a remote; `None` for one on this machine.
fn normalize(url: &str) -> Option<String> {
    let (host, path) = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split_once('/')?,
        // git@host:owner/name, but not C:\repo or ./repo.
        None => url.split_once(':').filter(|(h, _)| h.len() > 1 && !h.contains(['/', '\\']))?,
    };
    let host = host.rsplit('@').next()?.split(':').next()?;
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    (!host.is_empty() && !path.is_empty()).then(|| format!("{host}/{path}").to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_are_the_same_however_written() {
        for url in [
            "https://github.com/Ann/App.git",
            "https://ann:pw@github.com/ann/app",
            "git@github.com:ann/app.git",
            "ssh://git@github.com:22/ann/app/",
        ] {
            assert_eq!(normalize(url).as_deref(), Some("github.com/ann/app"), "{url}");
        }
        for url in ["/srv/git/app.git", "../app", "file:///srv/app", r"C:\git\app", "C:/git/app"] {
            assert_eq!(normalize(url), None, "{url}");
        }
    }

    #[test]
    fn folders_of_one_repository_are_one_project() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("ledger.db")).unwrap();
        let main = dir.path().join("checkout");
        std::fs::create_dir_all(main.join(".git/worktrees/fix")).unwrap();
        std::fs::write(main.join(".git/config"), "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:ann/app.git\n").unwrap();
        std::fs::write(main.join(".git/worktrees/fix/commondir"), "../..\n").unwrap();
        let fix = dir.path().join("fix");
        std::fs::create_dir_all(fix.join("src")).unwrap();
        std::fs::write(fix.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/fix").display())).unwrap();
        // A second independent clone of the same remote under another folder name.
        let mirror = dir.path().join("mirror");
        std::fs::create_dir_all(mirror.join(".git")).unwrap();
        std::fs::write(mirror.join(".git/config"), "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:ann/app.git\n").unwrap();
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        for d in [&main, &fix.join("src"), &mirror, &plain] {
            saw(&l, d).unwrap();
        }
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        // The linked worktree `fix` resolves directly to the main checkout's name (`checkout`),
        // while the separate clone (`mirror`) is linked through the shared remote.
        assert_eq!(crate::project_name(&fix.join("src")), "checkout");
        assert_eq!(repos(&l).unwrap(), BTreeMap::from([("github.com/ann/app".to_string(), names(&["checkout", "mirror"]))]));
        assert_eq!(same(&l, "mirror").unwrap(), names(&["app", "checkout", "mirror"]));
        assert_eq!(same(&l, "plain").unwrap(), names(&["plain"]));

        // What a teammate learned under the repository's name is recalled here.
        let e = crate::Episode::new("bob", crate::Space::Team, crate::Kind::Worked, Some("app".into()), "x");
        l.insert(&e, crate::ledger::Origin::Pulled, None).unwrap();
        assert_eq!(l.recent_for_project("checkout", 5).unwrap().len(), 1);
        assert_eq!(l.recent_for_project("plain", 5).unwrap().len(), 0);
    }
}
