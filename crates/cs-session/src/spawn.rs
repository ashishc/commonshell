//! Locating and launching the `claude` CLI in either mode.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};

use crate::{Mode, Settings, chat};

/// Variables a running Claude Code session sets for its own children. If
/// Commonshell is started from inside one, they would leak into every tab and
/// make each agent think it is a nested child (which, for one, turns off
/// transcript saving, breaking `--resume`). User configuration such as
/// `CLAUDE_CONFIG_DIR` or `ANTHROPIC_*` is passed through.
pub const PARENT_SESSION_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
];

/// When set (Claude sets it for its own tools' commands, so an app started
/// from a Claude session can inherit it), Claude Code ignores
/// `--dangerously-skip-permissions` and forces default mode. Yolo launches
/// explicitly set it to `"0"`.
pub const ENV_SCRUB: &str = "CLAUDE_CODE_SUBPROCESS_ENV_SCRUB";

/// Marks PATH in a shell's output, so banners and rc-file noise around it are ignored.
const PATH_MARK: &str = "__CS_PATH__";

/// PATH as `shell` prints it with `flags` (`-l`, or `-i -l` to also read
/// `~/.zshrc`/`~/.bashrc`, where many installers add their directory).
/// `None` if it fails or takes longer than `limit` (an rc file waiting on input).
fn shell_path(shell: &str, flags: &[&str], limit: std::time::Duration) -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = Command::new(shell)
        .args(flags)
        .arg("-c")
        .arg(format!("printf '{PATH_MARK}%s{PATH_MARK}' \"$PATH\""))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let text = String::from_utf8_lossy(&reader.join().ok()?).into_owned();
    let start = text.find(PATH_MARK)? + PATH_MARK.len();
    let len = text[start..].find(PATH_MARK)?;
    Some(text[start..start + len].to_string())
}

/// Directories CLIs commonly install to, for when the shell doesn't list them.
fn usual_bin_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".local/bin"),
        home.join(".claude/local"),
        // Amazon's toolbox (`claude`, `kiro-cli`), Bun, npm's user prefix.
        home.join(".toolbox/bin"),
        home.join(".bun/bin"),
        home.join(".npm-global/bin"),
    ]
}

/// PATH as the user's shell sets it. Apps launched from Finder get a bare
/// On Windows, start `cmd` without a console window flashing up (the app
/// has none). Elsewhere a no-op.
pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW)
    }
    #[cfg(not(windows))]
    cmd
}

/// PATH without Homebrew, nvm, ~/.local/bin or ~/.toolbox/bin, where `claude`
/// lives. A login shell alone misses directories added in `~/.zshrc`, so the
/// interactive login shell is asked too (with a time limit).
pub fn login_path() -> &'static OsString {
    static PATH: OnceLock<OsString> = OnceLock::new();
    PATH.get_or_init(|| {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| default_shell().display().to_string());
        let limit = std::time::Duration::from_secs(3);
        // Both at once, so a slow rc file costs at most `limit`.
        // Windows apps get the person's whole PATH already, and PowerShell has
        // no login mode to ask.
        let flags: &[&[&str]] = if cfg!(windows) { &[] } else { &[&["-i", "-l"], &["-l"]] };
        let asks: Vec<_> = flags
            .iter()
            .copied()
            .map(|flags| {
                let shell = shell.clone();
                std::thread::spawn(move || shell_path(&shell, flags, limit))
            })
            .collect();
        for p in asks.into_iter().filter_map(|t| t.join().ok().flatten()) {
            dirs.extend(std::env::split_paths(&p));
        }
        if let Some(cur) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&cur));
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        dirs.extend(usual_bin_dirs(&home));
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
        std::env::join_paths(dirs).unwrap_or_default()
    })
}

/// The user's shell, for shell tabs: `$SHELL`, else zsh (the macOS default).
pub fn login_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(default_shell)
}

/// PowerShell on Windows: PowerShell 7 (`pwsh`) when installed, else the
/// Windows PowerShell every Windows has.
#[cfg(windows)]
fn default_shell() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    crate::engines::resolve("pwsh", &path).unwrap_or_else(|| {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe")
    })
}

/// Arguments a shell tab starts its shell with: a login shell on macOS and
/// Linux; PowerShell has no such thing.
pub fn shell_tab_args() -> Vec<String> {
    if cfg!(windows) { vec!["-NoLogo".into()] } else { vec!["-l".into()] }
}

/// Arguments to run a custom shell command in the login shell.
pub fn shell_command_args(command: &str) -> Vec<String> {
    if cfg!(windows) {
        vec!["-NoLogo".into(), "-Command".into(), command.into()]
    } else {
        vec!["-l".into(), "-c".into(), command.into()]
    }
}

/// zsh (the macOS default), else bash (most Linux systems have no zsh).
#[cfg(not(windows))]
fn default_shell() -> PathBuf {
    ["/bin/zsh", "/bin/bash"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

/// The `claude` executable: the configured path, or the first one on PATH.
pub fn claude_bin(settings: &Settings) -> Result<PathBuf> {
    if let Some(p) = settings
        .claude_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
    {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(anyhow!("claude not found at {}", p.display()))
        };
    }
    crate::engines::resolve("claude", login_path())
        .context("could not find the `claude` CLI on PATH; install Claude Code or set its path in Settings")
}

/// Arguments for one launch. The first launch names the session; later ones
/// (mode switches, app restarts) resume it so the conversation carries over.
pub fn claude_args(mode: Mode, session_id: &str, resume: bool, settings: &Settings) -> Vec<String> {
    claude_args_with(mode, session_id, resume, settings, None)
}

/// Like [`claude_args`], with a note from the app appended to Claude's system
/// prompt (e.g. how to run tests the user watches in the microbrowser).
pub fn claude_args_with(
    mode: Mode,
    session_id: &str,
    resume: bool,
    settings: &Settings,
    note: Option<&str>,
) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    if mode == Mode::Chat {
        args.extend(
            [
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                // Permission prompts come to us as control requests (see chat::Decision).
                "--permission-prompt-tool",
                "stdio",
            ]
            .map(String::from),
        );
    }
    args.push(if resume { "--resume" } else { "--session-id" }.into());
    args.push(session_id.into());
    if let Some(m) = settings.model.as_deref().filter(|m| !m.trim().is_empty()) {
        args.extend(["--model".into(), m.trim().into()]);
    }
    if settings.permissions == crate::grade::Mode::Yolo {
        // Yolo: Claude never asks, whatever Settings → Claude → Permissions
        // says (a saved "default" there must not bring prompts back).
        args.push("--dangerously-skip-permissions".into());
    } else if let Some(p) = settings
        .permission_mode
        .as_deref()
        .filter(|p| !p.trim().is_empty())
    {
        args.extend(["--permission-mode".into(), p.trim().into()]);
    }
    if let Some(a) = settings.agent.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        args.extend(["--agent".into(), a.into()]);
    }
    let note = [note.map(str::to_string), app_note(settings)]
        .into_iter()
        .flatten()
        .filter(|n| !n.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if !note.is_empty() {
        args.extend(["--append-system-prompt".into(), note]);
    }
    args
}

/// Tells Claude where the app being built runs, so it opens it in the
/// microbrowser to see and use its UI (Settings → Claude → Your app).
pub fn app_note(settings: &Settings) -> Option<String> {
    let url = settings.app_url.as_deref().map(str::trim).filter(|u| !u.is_empty())?;
    let start = match settings.app_start.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cmd) => format!(
            " If it doesn't answer, start it from the project folder with `{cmd}` (in the background, so the session \
             isn't blocked) and wait until it answers."
        ),
        None => String::new(),
    };
    Some(format!(
        "The app being built: the user's app runs at {url}.{start} To see or use its UI, open it in the Commonshell \
         microbrowser with `cs test {url} \"<what to check>\" --target microbrowser`, or a .side file run with --target microbrowser \
         (see the microbrowser note), so the user watches; check UI changes there before saying they work."
    ))
}

/// The model and effort level Claude Code would pick right now (the user's
/// `~/.claude/settings.json`, or `CLAUDE_CODE_EFFORT_LEVEL`), as `--model` /
/// `--effort` arguments for whichever `args` doesn't set yet. An agent tab is
/// pinned to them at launch, so a settings change elsewhere never switches a
/// running tab's model (which would also throw away its prompt cache).
pub fn pin_model_and_effort(args: &[String]) -> Vec<String> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")));
    let user: serde_json::Value = dir
        .and_then(|d| std::fs::read_to_string(d.join("settings.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut out = Vec::new();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if !has("--model")
        && let Some(m) = user["model"].as_str().map(str::trim).filter(|m| !m.is_empty())
    {
        out.extend(["--model".to_string(), m.to_string()]);
    }
    let effort = std::env::var("CLAUDE_CODE_EFFORT_LEVEL").ok().or_else(|| user["effortLevel"].as_str().map(String::from));
    if !has("--effort")
        && let Some(e) = effort.map(|e| e.trim().to_string()).filter(|e| !e.is_empty())
    {
        out.extend(["--effort".to_string(), e]);
    }
    out
}

pub fn should_resume(session_id: &str) -> bool {
    chat::has_conversation(session_id)
}

/// Fall back to the home folder when a saved working directory is gone.
pub fn usable_cwd(cwd: &str) -> PathBuf {
    let p = Path::new(cwd);
    if p.is_dir() {
        p.to_path_buf()
    } else {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)] // shell-script stand-ins
    #[test]
    fn shell_path_reads_past_banners_and_gives_up_on_a_hung_shell() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let noisy = dir.path().join("noisy");
        std::fs::write(&noisy, "#!/bin/sh\necho 'Welcome!'\nPATH=/from/rc:/usr/bin\neval \"$2\"\necho bye\n").unwrap();
        let hung = dir.path().join("hung");
        std::fs::write(&hung, "#!/bin/sh\nsleep 30\n").unwrap();
        for p in [&noisy, &hung] {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let limit = std::time::Duration::from_millis(500);
        assert_eq!(
            super::shell_path(noisy.to_str().unwrap(), &[], limit).as_deref(),
            Some("/from/rc:/usr/bin")
        );
        let t = std::time::Instant::now();
        assert_eq!(super::shell_path(hung.to_str().unwrap(), &[], limit), None);
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn default_agent_and_app_reach_claude() {
        let settings = Settings {
            agent: Some(" code-reviewer ".into()),
            app_url: Some("http://localhost:3000".into()),
            app_start: Some("npm run dev".into()),
            ..Settings::default()
        };
        let args = claude_args_with(Mode::Chat, "s1", false, &settings, Some("Microbrowser note."));
        let at = args.iter().position(|a| a == "--agent").expect("--agent");
        assert_eq!(args[at + 1], "code-reviewer");
        let at = args.iter().position(|a| a == "--append-system-prompt").expect("note");
        let note = &args[at + 1];
        assert!(note.starts_with("Microbrowser note.\n\nThe app being built"), "{note}");
        assert!(note.contains("http://localhost:3000") && note.contains("`npm run dev`"), "{note}");
        // Unset: neither appears.
        let plain = claude_args_with(Mode::Chat, "s1", false, &Settings::default(), None);
        assert!(!plain.iter().any(|a| a == "--agent" || a == "--append-system-prompt"));
    }

    use super::*;

    #[test]
    fn chat_args_start_new_session() {
        let a = claude_args(Mode::Chat, "s1", false, &Settings::default());
        assert_eq!(
            a,
            [
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-prompt-tool",
                "stdio",
                "--session-id",
                "s1"
            ]
        );
    }

    #[test]
    fn terminal_args_resume_with_options() {
        let s = Settings {
            model: Some("opus".into()),
            permission_mode: Some("acceptEdits".into()),
            ..Settings::default()
        };
        assert_eq!(
            claude_args(Mode::Terminal, "s1", true, &s),
            [
                "--resume",
                "s1",
                "--model",
                "opus",
                "--permission-mode",
                "acceptEdits"
            ]
        );
    }

    #[test]
    fn yolo_skips_permissions_and_non_yolo_keeps_permission_mode() {
        use crate::grade::Mode as P;
        let skip = "--dangerously-skip-permissions";
        for mode in [Mode::Chat, Mode::Terminal] {
            // Yolo wins over any saved Claude permission mode.
            for pm in [None, Some("default"), Some("acceptEdits"), Some("bypassPermissions")] {
                let s = Settings {
                    permissions: P::Yolo,
                    permission_mode: pm.map(String::from),
                    ..Settings::default()
                };
                let a = claude_args(mode, "s1", false, &s);
                assert!(a.iter().any(|x| x == skip), "{a:?}");
                assert!(!a.iter().any(|x| x == "--permission-mode"), "{a:?}");
            }
            for p in [P::Balanced, P::Shadow, P::Task] {
                let s = Settings {
                    permissions: p,
                    permission_mode: Some("default".into()),
                    ..Settings::default()
                };
                let a = claude_args(mode, "s1", false, &s);
                assert!(!a.iter().any(|x| x == skip), "{a:?}");
                assert!(a.windows(2).any(|w| w == ["--permission-mode", "default"]), "{a:?}");
            }
        }
    }

    #[test]
    fn blank_options_are_omitted() {
        let s = Settings {
            model: Some(" ".into()),
            permission_mode: Some(String::new()),
            ..Settings::default()
        };
        assert_eq!(
            claude_args(Mode::Terminal, "s1", false, &s),
            ["--session-id", "s1"]
        );
    }

    #[test]
    fn app_note_is_appended_to_the_system_prompt() {
        let a = claude_args_with(
            Mode::Terminal,
            "s1",
            false,
            &Settings::default(),
            Some("Use cs test"),
        );
        assert_eq!(a[a.len() - 2..], ["--append-system-prompt", "Use cs test"]);
        let b = claude_args_with(
            Mode::Terminal,
            "s1",
            false,
            &Settings::default(),
            Some("  "),
        );
        assert!(!b.contains(&"--append-system-prompt".to_string()));
    }

    #[test]
    fn missing_cwd_falls_back() {
        assert!(usable_cwd("/definitely/not/here").is_dir());
    }
}
