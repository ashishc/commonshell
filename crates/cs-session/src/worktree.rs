//! A session in its own git worktree: its own branch and its own folder, so
//! agents working on the same repo at the same time don't touch each other's
//! files. Worktrees live outside the repo (so they never show up in its
//! `git status`) and outside Commonshell's data folder (which agents may not
//! write to): `~/.commonshell/worktrees/<repo>/<session>`.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

/// The worktree a session runs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    /// The repository it belongs to (its top folder).
    pub repo: String,
    /// The worktree's own folder, where the session runs.
    pub path: String,
    /// The session's branch, `cs/<session>`.
    pub branch: String,
    /// What the branch started from: the repo's branch at the time (or a commit).
    pub base: String,
}

/// What closing a session did with its worktree.
#[derive(Debug, PartialEq, Eq)]
pub enum Released {
    /// Nothing was uncommitted: the folder is gone; the branch stays in the repo.
    Removed,
    /// Uncommitted changes: the folder is kept so no work is lost.
    KeptChanges,
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = crate::spawn::no_window(&mut Command::new("git"))
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("couldn't run git")?;
    if !out.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Where worktrees are made.
pub fn root() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("no home folder")?;
    Ok(PathBuf::from(home).join(".commonshell").join("worktrees"))
}

/// Make a worktree for session `id`, on a new branch from the repo's current branch.
pub fn create(cwd: &Path, id: &str) -> Result<Worktree> {
    create_in(&root()?, cwd, id)
}

pub fn create_in(root: &Path, cwd: &Path, id: &str) -> Result<Worktree> {
    let repo = PathBuf::from(
        git(cwd, &["rev-parse", "--show-toplevel"]).map_err(|_| anyhow!("{} isn't in a git repository", cwd.display()))?,
    );
    let base = match git(&repo, &["symbolic-ref", "--quiet", "--short", "HEAD"]) {
        Ok(branch) => branch,
        Err(_) => git(&repo, &["rev-parse", "HEAD"])?, // detached: start from the commit
    };
    let short: String = id.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    let path = root.join(&name).join(&short);
    std::fs::create_dir_all(root.join(&name))?;
    let branch = format!("cs/{short}");
    git(&repo, &["worktree", "add", "-b", &branch, &path.to_string_lossy(), &base])?;
    Ok(Worktree { repo: repo.display().to_string(), path: path.display().to_string(), branch, base })
}

/// When its session closes: remove a worktree with nothing uncommitted (its
/// branch, with any commits on it, stays in the repo), and keep one with
/// uncommitted or untracked changes, so closing a tab never loses work.
pub fn release(wt: &Worktree) -> Result<Released> {
    let path = Path::new(&wt.path);
    if !path.exists() {
        return Ok(Released::Removed);
    }
    if !git(path, &["status", "--porcelain"])?.is_empty() {
        return Ok(Released::KeptChanges);
    }
    git(Path::new(&wt.repo), &["worktree", "remove", &wt.path])?;
    Ok(Released::Removed)
}

/// Bring back a worktree that was removed when its session closed, on its
/// branch and at the same folder, so the session reopens where it was (its
/// conversation is tied to that folder).
pub fn restore(wt: &Worktree) -> Result<()> {
    if Path::new(&wt.path).exists() {
        return Ok(());
    }
    let repo = Path::new(&wt.repo);
    git(repo, &["worktree", "prune"])?;
    git(repo, &["worktree", "add", &wt.path, &wt.branch])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "Test"],
        ] {
            git(p, args).unwrap();
        }
        std::fs::write(p.join("app.txt"), "one\n").unwrap();
        git(p, &["add", "."]).unwrap();
        git(p, &["commit", "-q", "-m", "start"]).unwrap();
        dir
    }

    #[test]
    fn two_sessions_on_one_repo_dont_touch_each_others_files() {
        let (repo, root) = (repo(), tempfile::tempdir().unwrap());
        let a = create_in(root.path(), repo.path(), "aaaaaaaa-1111").unwrap();
        let b = create_in(root.path(), repo.path(), "bbbbbbbb-2222").unwrap();
        assert_eq!((a.branch.as_str(), b.base.as_str()), ("cs/aaaaaaaa", "main"));
        std::fs::write(Path::new(&a.path).join("app.txt"), "from a\n").unwrap();
        std::fs::write(Path::new(&b.path).join("app.txt"), "from b\n").unwrap();
        git(Path::new(&a.path), &["commit", "-qam", "a"]).unwrap();
        // The other session and the repo itself still have their own copies.
        assert_eq!(std::fs::read_to_string(Path::new(&b.path).join("app.txt")).unwrap(), "from b\n");
        assert_eq!(std::fs::read_to_string(repo.path().join("app.txt")).unwrap(), "one\n");
        assert_eq!(git(repo.path(), &["status", "--porcelain"]).unwrap(), "", "worktrees stay out of the repo's status");
    }

    #[test]
    fn closing_removes_clean_worktrees_and_keeps_ones_with_changes() {
        let (repo, root) = (repo(), tempfile::tempdir().unwrap());
        let clean = create_in(root.path(), repo.path(), "cccccccc").unwrap();
        git(Path::new(&clean.path), &["commit", "-q", "--allow-empty", "-m", "work"]).unwrap();
        assert_eq!(release(&clean).unwrap(), Released::Removed);
        assert!(!Path::new(&clean.path).exists());
        assert!(git(repo.path(), &["rev-parse", "--verify", "cs/cccccccc"]).is_ok(), "the branch and its commit stay");

        // Reopening brings it back on its branch, at the same folder.
        restore(&clean).unwrap();
        assert_eq!(git(Path::new(&clean.path), &["symbolic-ref", "--short", "HEAD"]).unwrap(), "cs/cccccccc");

        let dirty = create_in(root.path(), repo.path(), "dddddddd").unwrap();
        std::fs::write(Path::new(&dirty.path).join("new.txt"), "unsaved\n").unwrap();
        assert_eq!(release(&dirty).unwrap(), Released::KeptChanges);
        assert!(Path::new(&dirty.path).join("new.txt").exists(), "nothing is lost");
    }

    #[test]
    fn a_folder_outside_git_is_refused() {
        let (plain, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let e = create_in(root.path(), plain.path(), "eeeeeeee").unwrap_err();
        assert!(e.to_string().contains("isn't in a git repository"), "{e}");
    }
}
