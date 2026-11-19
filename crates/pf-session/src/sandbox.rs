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

/// Whether an agent's command already runs itself in a sandbox: Amazon
/// Toolbox's `kiro-cli` is a script that execs `aim sandbox --client …`.
/// macOS refuses a second Seatbelt sandbox inside the first ("sandbox
/// initialization failed"), so such an agent keeps its own and gets no
/// Commonshell one on top.
pub fn sandboxes_itself(bin: &Path) -> bool {
    let Ok(mut real) = std::fs::canonicalize(bin) else { return false };
    // `~/.toolbox/bin/<cmd>` is Toolbox's launcher; its globalInfo.json says
    // which file it runs (`Commands.<cmd>.Path`).
    if real.file_name().is_some_and(|n| n == "toolbox-exec")
        && let Some(tools) = real.parent().and_then(Path::parent).and_then(Path::parent)
        && let Some(cmd) = bin.file_name().and_then(|n| n.to_str())
        && let Ok(info) = std::fs::read_to_string(tools.join("globalInfo.json"))
        && let Ok(info) = serde_json::from_str::<serde_json::Value>(&info)
        && let Some(path) = info["Commands"][cmd]["Path"].as_str()
    {
        real = path.into();
    }
    let Ok(head) = std::fs::read(&real).map(|b| b.into_iter().take(8 * 1024).collect::<Vec<u8>>())
    else {
        return false;
    };
    head.starts_with(b"#!") && String::from_utf8_lossy(&head).contains("aim sandbox")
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
        // Kiro CLI's sign-in, history and settings database.
        h("Library/Application Support/kiro-cli"),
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
    fn an_agent_that_sandboxes_itself_is_seen() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let shim = dir.path().join("kiro-cli");
        std::fs::write(&shim, "#!/bin/bash\nif command -v aim >/dev/null; then\n  exec aim sandbox --client kiro-cli \"$@\"\nfi\n").unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&shim, &link).unwrap();
        assert!(sandboxes_itself(&link));
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "#!/bin/sh\nexec kiro-cli-chat \"$@\"\n").unwrap();
        assert!(!sandboxes_itself(&plain));
        assert!(!sandboxes_itself(&dir.path().join("missing")));

        // Toolbox: bin/<cmd> -> tools/toolbox/<v>/toolbox-exec, which runs the
        // file globalInfo.json names.
        let tools = dir.path().join("tools");
        std::fs::create_dir_all(tools.join("toolbox/1.0")).unwrap();
        std::fs::write(tools.join("toolbox/1.0/toolbox-exec"), "\u{7f}ELF").unwrap();
        std::fs::write(
            tools.join("globalInfo.json"),
            serde_json::json!({"Commands": {"kiro-cli": {"Path": shim}}}).to_string(),
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        let cmd = dir.path().join("bin/kiro-cli");
        std::os::unix::fs::symlink(tools.join("toolbox/1.0/toolbox-exec"), &cmd).unwrap();
        assert!(sandboxes_itself(&cmd));
        let other = dir.path().join("bin/other");
        std::os::unix::fs::symlink(tools.join("toolbox/1.0/toolbox-exec"), &other).unwrap();
        assert!(!sandboxes_itself(&other));
    }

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
