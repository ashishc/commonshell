//! A sandbox for other coding agents in Autonomous mode: the agent's
//! process (and everything it runs) can write only inside the project, temp
//! folders and the usual caches. Commonshell's own state, keys, every agent's
//! settings and the repository's hooks stay out of reach even there. Reads
//! and the network are unrestricted (agents need both to work).
//!
//! On macOS it uses `sandbox-exec` with a generated profile (later rules
//! win). On Linux it uses bubblewrap (`bwrap`): the whole file system
//! read-only, the writable places bound back writable, then the protected
//! ones bound read-only over them. Elsewhere, or without a working `bwrap`,
//! there is no sandbox and `available` says so (Autonomous then acts as
//! Balanced).

use std::path::Path;

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Whether this machine can sandbox agents.
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    return linux::available();
    #[cfg(not(target_os = "linux"))]
    return cfg!(target_os = "macos") && Path::new(SANDBOX_EXEC).exists();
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
        h(".commonshell"),
        // The data folder from before the rename (or its link to the new one).
        h(&format!(".{}", crate::legacy::APP_NAME)),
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
    #[cfg(target_os = "linux")]
    return linux::wrap(argv, project, home);
    #[cfg(not(target_os = "linux"))]
    seatbelt(argv, project, home)
}

/// `argv` under `sandbox-exec` (macOS).
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn seatbelt(argv: &[String], project: &Path, home: &Path) -> Vec<String> {
    let mut out = vec![
        SANDBOX_EXEC.to_string(),
        "-p".into(),
        profile(project, home),
    ];
    out.extend(argv.iter().cloned());
    out
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;

    /// `bwrap`, if it is installed and may make a sandbox here (some systems
    /// turn off the unprivileged user namespaces it needs).
    fn bwrap() -> Option<&'static Path> {
        static BWRAP: OnceLock<Option<PathBuf>> = OnceLock::new();
        BWRAP
            .get_or_init(|| {
                let bin = ["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"]
                    .into_iter()
                    .map(PathBuf::from)
                    .find(|p| p.is_file())?;
                Command::new(&bin)
                    .args(["--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev", "--", "/bin/true"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
                    .then_some(bin)
            })
            .as_deref()
    }

    pub fn available() -> bool {
        bwrap().is_some()
    }

    /// Where the agent may write, and what stays read-only inside those.
    fn places(project: &Path, home: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let h = |rel: &str| home.join(rel);
        let mut writable = vec![
            project.to_path_buf(),
            "/tmp".into(),
            "/var/tmp".into(),
            h(".cache"),
            h(".local"),
            h(".npm"),
            h(".cargo/registry"),
            h(".cargo/git"),
            h(".rustup"),
            h(".config"),
            h(".kiro"),
            h(".gemini"),
            h(".codex"),
        ];
        // Per-user sockets and temp folders (D-Bus, $TMPDIR).
        for var in ["XDG_RUNTIME_DIR", "TMPDIR"] {
            if let Some(dir) = std::env::var_os(var).filter(|d| !d.is_empty()) {
                writable.push(dir.into());
            }
        }
        let protected = vec![
            h(".commonshell"),
            h(&format!(".{}", crate::legacy::APP_NAME)),
            h(".ssh"),
            h(".gnupg"),
            // The desktop keyring's files (GNOME Keyring, KWallet).
            h(".local/share/keyrings"),
            h(".local/share/kwalletd"),
            h(".claude"),
            h(".config/opencode/opencode.json"),
            h(".gemini/settings.json"),
            h(".kiro/settings"),
            h(".codex/config.toml"),
            project.join(".git/hooks"),
            project.join(".git/config"),
            project.join(".kiro/hooks"),
        ];
        (writable, protected)
    }

    /// bwrap binds only what exists, so missing places are left out: a
    /// missing writable folder can't be created, and a missing protected one
    /// has nothing in it to protect.
    fn existing(paths: Vec<PathBuf>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in paths.iter().filter_map(|p| std::fs::canonicalize(p).ok()) {
            let p = p.display().to_string();
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    pub fn wrap(argv: &[String], project: &Path, home: &Path) -> Vec<String> {
        let bin = bwrap().unwrap_or(Path::new("/usr/bin/bwrap")).display().to_string();
        let mut out: Vec<String> = vec![bin];
        out.extend(
            ["--die-with-parent", "--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev"].map(String::from),
        );
        let (writable, protected) = places(project, home);
        for p in existing(writable) {
            out.extend(["--bind".into(), p.clone(), p]);
        }
        // After the writable binds, so these win inside them.
        for p in existing(protected) {
            out.extend(["--ro-bind".into(), p.clone(), p]);
        }
        out.push("--".into());
        out.extend(argv.iter().cloned());
        out
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_binds_writable_then_protected_places() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let project = home.join("code/app");
        std::fs::create_dir_all(project.join(".git/hooks")).unwrap();
        std::fs::create_dir_all(home.join(".cache")).unwrap();
        let argv = wrap(&["/bin/echo".into(), "hi".into()], &project, &home);
        let at = |flag: &str, p: &Path| {
            let p = std::fs::canonicalize(p).unwrap().display().to_string();
            argv.windows(3).position(|w| w[0] == flag && w[1] == p && w[2] == p)
        };
        let project_rw = at("--bind", &project).expect("the project is writable");
        let hooks_ro = at("--ro-bind", &project.join(".git/hooks")).expect("hooks are protected");
        assert!(project_rw < hooks_ro, "protected binds come after writable ones");
        assert!(at("--bind", &home.join(".cache")).is_some());
        assert!(!argv.iter().any(|a| a.ends_with(".npm")), "missing places are left out");
        assert_eq!(argv[argv.len() - 3..], ["--", "/bin/echo", "hi"]);
    }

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
        std::fs::create_dir_all(home.join(".commonshell")).unwrap();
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
            !try_write(&home.join(".commonshell/sessions.json")),
            "Commonshell's state"
        );
        assert!(
            !try_write(&project.join(".git/hooks/pre-commit")),
            "the repository's hooks"
        );
        assert!(!home.join("elsewhere.txt").exists());
    }
}
