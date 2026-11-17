//! A macOS sandbox for other coding agents in Autonomous mode: the agent's
//! process (and everything it runs) can write only inside the project, temp
//! folders and the usual caches. Commonshell's own state, keys, every agent's
//! settings and the repository's hooks stay out of reach even there. Reads
//! and the network are unrestricted (agents need both to work).
//!
//! Uses `sandbox-exec` with a generated profile (later rules win).

use std::path::Path;

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Whether this machine can sandbox agents.
pub fn available() -> bool {
    cfg!(target_os = "macos") && Path::new(SANDBOX_EXEC).exists()
}

fn quote(p: &Path) -> String {
    format!(
        "\"{}\"",
        p.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

/// The sandbox profile for an agent working in `project`.
pub fn profile(project: &Path, home: &Path) -> String {
    let h = |rel: &str| quote(&home.join(rel));
    let writable = [
        quote(project),
        "\"/private/tmp\"".into(),
        "\"/private/var/folders\"".into(),
        "\"/dev\"".into(),
        h(".cache"),
        h(".local"),
        h(".npm"),
        h(".cargo/registry"),
        h(".cargo/git"),
        h(".rustup"),
        h("Library/Caches"),
        h(".config"),
        h(".kiro"),
        h(".gemini"),
        h(".codex"),
    ];
    let protected = [
        h(".pathfinder"),
        h(".ssh"),
        h(".gnupg"),
        h("Library/Keychains"),
        h(".claude"),
        h(".config/opencode/opencode.json"),
        h(".gemini/settings.json"),
        h(".kiro/settings"),
        h(".codex/config.toml"),
        quote(&project.join(".git/hooks")),
        quote(&project.join(".git/config")),
        quote(&project.join(".kiro/hooks")),
    ];
    format!(
        "(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write* {})\n(deny file-write* {})\n",
        writable.map(|p| format!("(subpath {p})")).join(" "),
        protected.map(|p| format!("(subpath {p})")).join(" "),
    )
}

/// `argv` run inside the sandbox for `project`.
pub fn wrap(argv: &[String], project: &Path, home: &Path) -> Vec<String> {
    let mut out = vec![
        SANDBOX_EXEC.to_string(),
        "-p".into(),
        profile(project, home),
    ];
    out.extend(argv.iter().cloned());
    out
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn writes_only_where_allowed() {
        if !available() {
            return;
        }
        // A fake home and project, both under a folder the profile doesn't open.
        let root = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let home = root.path().join("home");
        let project = home.join("code/app");
        std::fs::create_dir_all(project.join(".git/hooks")).unwrap();
        std::fs::create_dir_all(home.join(".pathfinder")).unwrap();
        std::fs::create_dir_all(home.join(".cache")).unwrap();
        let try_write = |path: &Path| {
            let argv = wrap(
                &[
                    "/bin/sh".into(),
                    "-c".into(),
                    format!("echo x > '{}'", path.display()),
                ],
                &project,
                &home,
            );
            Command::new(&argv[0])
                .args(&argv[1..])
                .status()
                .unwrap()
                .success()
        };
        assert!(try_write(&project.join("ok.txt")), "inside the project");
        assert!(try_write(&home.join(".cache/c")), "caches");
        assert!(
            !try_write(&home.join("elsewhere.txt")),
            "outside the project"
        );
        assert!(
            !try_write(&home.join(".pathfinder/sessions.json")),
            "Commonshell's state"
        );
        assert!(
            !try_write(&project.join(".git/hooks/pre-commit")),
            "the repository's hooks"
        );
        assert!(!home.join("elsewhere.txt").exists());
    }
}
