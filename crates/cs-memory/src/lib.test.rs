//! Regression tests for `project_name`: normal checkouts, linked git
//! worktrees, cross-worktree memory recall, and non-git fallbacks.

use std::path::Path;
use std::process::Command;

use super::{Episode, Kind, Ledger, Space, ledger::Origin, project_name};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git must be installed to run worktree tests");
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_repo(path: &Path) {
    std::fs::create_dir_all(path.join("src/nested")).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
    std::fs::write(path.join("src/nested/lib.rs"), "// hello\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "initial"]);
}

#[test]
fn main_checkout_keeps_repository_directory_name() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("my-app");
    init_repo(&repo);

    assert_eq!(project_name(&repo), "my-app");
    assert_eq!(project_name(&repo.join("src/nested")), "my-app");
}

#[test]
fn linked_worktrees_resolve_to_main_repository_and_share_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("commonshell");
    init_repo(&main);

    let wt_a = tmp.path().join("worktrees/task-alpha");
    let wt_b = tmp.path().join("worktrees/task-beta");
    std::fs::create_dir_all(tmp.path().join("worktrees")).unwrap();
    git(&main, &["worktree", "add", "-q", "-b", "alpha", wt_a.to_str().unwrap()]);
    git(&main, &["worktree", "add", "-q", "-b", "beta", wt_b.to_str().unwrap()]);

    // Main checkout and both linked worktrees (root and subdirectories) resolve
    // to the exact same project identity.
    assert_eq!(project_name(&main), "commonshell");
    assert_eq!(project_name(&wt_a), "commonshell");
    assert_eq!(project_name(&wt_a.join("src/nested")), "commonshell");
    assert_eq!(project_name(&wt_b), "commonshell");
    assert_eq!(project_name(&wt_b.join("src/nested")), "commonshell");

    // Memory recorded from one worktree is recalled from the other and from main,
    // even with no git remote configured.
    let ledger = Ledger::open(&tmp.path().join("ledger.db")).unwrap();
    let recorded_project = project_name(&wt_a);
    let ep = Episode::new(
        "alice",
        Space::Private,
        Kind::Worked,
        Some(recorded_project),
        "Run cargo test -p cs-memory before opening a PR",
    );
    ledger.insert(&ep, Origin::Local, None).unwrap();

    let recalled_in_b = ledger
        .recent_for_project(&project_name(&wt_b), 10)
        .unwrap();
    assert_eq!(recalled_in_b.len(), 1);
    assert_eq!(recalled_in_b[0].uuid, ep.uuid);

    let recalled_in_main = ledger
        .recent_for_project(&project_name(&main), 10)
        .unwrap();
    assert_eq!(recalled_in_main.len(), 1);
    assert_eq!(recalled_in_main[0].uuid, ep.uuid);
}

#[test]
fn non_git_directory_falls_back_to_folder_name() {
    let tmp = tempfile::tempdir().unwrap();
    let plain = tmp.path().join("scratch-notes");
    let nested = plain.join("deep/sub");
    std::fs::create_dir_all(&nested).unwrap();

    assert_eq!(project_name(&plain), "scratch-notes");
    assert_eq!(project_name(&nested), "sub");
}

#[test]
fn relative_gitdir_worktree_resolves_to_main_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("main-repo");
    std::fs::create_dir_all(main.join(".git/worktrees/feat")).unwrap();
    std::fs::write(main.join(".git/worktrees/feat/commondir"), "../..\n").unwrap();

    let wt = tmp.path().join("linked/feat");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(
        wt.join(".git"),
        "gitdir: ../../main-repo/.git/worktrees/feat\n",
    )
    .unwrap();

    assert_eq!(project_name(&wt), "main-repo");
    assert_eq!(project_name(&wt.join("src")), "main-repo");
}

#[test]
fn bare_repo_worktrees_resolve_to_same_project_tag() {
    let tmp = tempfile::tempdir().unwrap();
    let bare = tmp.path().join("service.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "--bare", "-q"]);

    let wt1 = tmp.path().join("wt-one");
    let wt2 = tmp.path().join("wt-two");
    git(&bare, &["worktree", "add", "-q", "--orphan", "-b", "one", wt1.to_str().unwrap()]);
    git(&bare, &["worktree", "add", "-q", "--orphan", "-b", "two", wt2.to_str().unwrap()]);

    assert_eq!(project_name(&wt1), "service");
    assert_eq!(project_name(&wt2), "service");
}

#[test]
fn separate_git_dir_and_broken_git_file_keep_checkout_folder_name() {
    let tmp = tempfile::tempdir().unwrap();

    // Separate git dir (no commondir file) keeps checkout directory name,
    // matching pre-fix non-worktree behaviour.
    let ext_git = tmp.path().join("external-git");
    let sep_repo = tmp.path().join("sep-checkout");
    std::fs::create_dir_all(&sep_repo).unwrap();
    git(
        tmp.path(),
        &[
            "init",
            "-q",
            "--separate-git-dir",
            ext_git.to_str().unwrap(),
            sep_repo.to_str().unwrap(),
        ],
    );
    assert_eq!(project_name(&sep_repo), "sep-checkout");

    // Broken/dangling .git file falls back gracefully to its directory name.
    let broken = tmp.path().join("broken-wt");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join(".git"), "gitdir: /nonexistent/path/worktrees/x\n").unwrap();
    assert_eq!(project_name(&broken), "broken-wt");
}
