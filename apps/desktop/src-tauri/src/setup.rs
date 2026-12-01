//! First-run setup: what Commonshell needs on this computer and whether it is
//! there, for the Setup card in Settings. Claude Code is not bundled (it
//! must be installed and run as Anthropic publishes it), so the card offers
//! Anthropic's own installer; signing in happens in Claude Code itself.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Anthropic's installer for Claude Code (installs to ~/.local/bin/claude).
#[cfg(not(windows))]
const CLAUDE_INSTALLER: &str = "curl -fsSL https://claude.ai/install.sh | bash";
/// Anthropic's installer for Claude Code on Windows (PowerShell).
#[cfg(windows)]
const CLAUDE_INSTALLER: &str = "irm https://claude.ai/install.ps1 | iex";
/// Commonshell needs Windows 10 version 1809 (build 17763) or later: ConPTY,
/// Unix domain sockets and WebView2.
#[cfg_attr(not(windows), allow(dead_code))]
const MIN_WINDOWS_BUILD: u32 = 17763;
/// Claude Code supports macOS 13 and later.
const MIN_MACOS: u32 = 13;

/// Run a command for at most `limit`, killing it after that. `None` if it
/// could not start or ran out of time.
fn run_for(mut cmd: Command, limit: Duration) -> Option<Output> {
    let mut child = cs_core::platform::no_window(&mut cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    // Drain both pipes while waiting, so a chatty command cannot block.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    Some(Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// A program on the user's login PATH (apps started from Finder lack it).
fn on_login_path(name: &str) -> Option<PathBuf> {
    cs_core::platform::find_program(name, cs_session::spawn::login_path())
}

fn with_login_path(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env("PATH", cs_session::spawn::login_path());
    cmd
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn claude(claude_path: Option<String>) -> Value {
    let settings = cs_session::Settings {
        claude_path,
        ..Default::default()
    };
    let Ok(path) = cs_session::spawn::claude_bin(&settings) else {
        return json!({"found": false, "installer": CLAUDE_INSTALLER});
    };
    let mut cmd = with_login_path(&path);
    cmd.arg("--version");
    let version = run_for(cmd, Duration::from_secs(10))
        .filter(|o| o.status.success())
        .map(|o| first_line(&o.stdout));
    json!({"found": version.is_some(), "path": path, "version": version, "installer": CLAUDE_INSTALLER})
}

/// Kiro CLI: found on the login PATH, its version, and whether it's signed in
/// (`kiro-cli whoami`). Optional: Commonshell runs it when a tab picks Kiro.
fn kiro() -> Value {
    let Some(path) = cs_session::engines::resolve("kiro-cli", cs_session::spawn::login_path()) else {
        return json!({"found": false});
    };
    let mut cmd = with_login_path(&path);
    cmd.arg("--version");
    let version = run_for(cmd, Duration::from_secs(10))
        .filter(|o| o.status.success())
        .map(|o| first_line(&o.stdout));
    let mut cmd = with_login_path(&path);
    cmd.arg("whoami");
    let signed_in = run_for(cmd, Duration::from_secs(10)).is_some_and(|o| o.status.success());
    json!({"found": version.is_some(), "path": path, "version": version, "signed_in": signed_in})
}

fn chrome() -> Value {
    if cfg!(target_os = "linux") {
        let path = ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]
            .into_iter()
            .find_map(on_login_path);
        return json!({"found": path.is_some(), "path": path});
    }
    if cfg!(windows) {
        let path = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(|root| PathBuf::from(root).join(r"Google\Chrome\Application\chrome.exe"))
            .find(|p| p.is_file());
        return json!({"found": path.is_some(), "path": path});
    }
    let app = "Google Chrome.app/Contents/MacOS/Google Chrome";
    let path = [
        PathBuf::from("/Applications").join(app),
        home().join("Applications").join(app),
    ]
    .into_iter()
    .find(|p| p.is_file());
    json!({"found": path.is_some(), "path": path})
}

/// Docker runs the learning-memory graph; without it memory works from the
/// local ledger only.
fn docker() -> Value {
    let Some(path) = on_login_path("docker") else {
        return json!({"found": false, "running": false});
    };
    let mut cmd = with_login_path(&path);
    cmd.args(["info", "--format", "{{.ServerVersion}}"]);
    let running = run_for(cmd, Duration::from_secs(8)).is_some_and(|o| o.status.success());
    json!({"found": true, "path": path, "running": running})
}

/// Whether the memory graph answers (localhost only, a short wait), or is
/// turned off (`cs agent off memory_graph`).
fn memory_graph() -> Value {
    let Ok(cfg) = cs_memory::Config::load() else {
        return json!({"up": false});
    };
    if !cfg.features.on(cs_memory::Feature::MemoryGraph) {
        return json!({"up": false, "off": true});
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let cfg2 = cfg.clone();
    std::thread::spawn(move || {
        let up = cs_memory::graphiti::Graphiti::connect(&cfg2)
            .and_then(|mut g| g.status())
            .is_ok();
        let _ = tx.send(up);
    });
    let up = rx.recv_timeout(Duration::from_secs(4)).unwrap_or(false);
    json!({"up": up, "url": cfg.graphiti_url})
}

/// The `cs` launcher inside the app, and whether a terminal finds it.
fn cs() -> Value {
    let launcher = PathBuf::from(crate::microbrowser::cs_command());
    let linked = on_login_path("cs")
        .and_then(|p| p.canonicalize().ok())
        .is_some_and(|p| launcher.canonicalize().is_ok_and(|l| l == p));
    // The app's own PATH is from when it started; a terminal opened now reads
    // the one saved for the user.
    #[cfg(windows)]
    let linked = linked || launcher.parent().is_some_and(windows_path::has);
    json!({"launcher": launcher, "bundled": launcher.is_absolute(), "on_path": linked})
}

/// The operating system row. On Linux: the distribution from os-release,
/// with no minimum (the .deb names the libraries it needs).
fn macos() -> Value {
    if cfg!(target_os = "linux") {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let name = release
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .map(|v| v.trim_matches('"').to_string())
            .unwrap_or_else(|| "Linux".into());
        return json!({"name": "Linux", "version": name, "supported": true, "minimum": 0});
    }
    #[cfg(windows)]
    {
        // `ver` prints "Microsoft Windows [Version 10.0.26200.7171]".
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "ver"]);
        let text = run_for(cmd, Duration::from_secs(5))
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let (version, supported) = windows_version(&text);
        return json!({"name": "Windows", "version": version, "supported": supported, "minimum": 10});
    }
    #[allow(unreachable_code)]
    let mut cmd = Command::new("/usr/bin/sw_vers");
    cmd.arg("-productVersion");
    let version = run_for(cmd, Duration::from_secs(5))
        .map(|o| first_line(&o.stdout))
        .unwrap_or_default();
    let major: u32 = version
        .split('.')
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    json!({"version": version, "supported": major >= MIN_MACOS, "minimum": MIN_MACOS})
}

/// "Windows 11 (build 26200)" and whether it's new enough, from `ver`'s
/// "Microsoft Windows [Version 10.0.26200.7171]". Windows 11 still says 10.0.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_version(ver: &str) -> (String, bool) {
    let build: u32 = ver
        .split("Version ")
        .nth(1)
        .and_then(|v| v.trim().trim_end_matches(']').split('.').nth(2))
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    if build == 0 {
        return ("Windows".into(), true);
    }
    let name = if build >= 22000 { "11" } else { "10" };
    (format!("Windows {name} (build {build})"), build >= MIN_WINDOWS_BUILD)
}

/// Everything the Setup card shows. `claude_path` is the path set in
/// Settings, if any.
#[tauri::command]
pub async fn setup_status(claude_path: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        json!({
            "macos": macos(),
            "claude": claude(claude_path),
            "kiro": kiro(),
            "chrome": chrome(),
            "docker": docker(),
            "memory_graph": memory_graph(),
            "cs": cs(),
        })
    })
    .await
    .map_err(|e| e.to_string())
}

/// Install Claude Code with Anthropic's installer. Runs only when the user
/// clicks Install; returns the installer's last lines.
#[tauri::command]
pub async fn setup_install_claude() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(not(windows))]
        let mut cmd = with_login_path(Path::new("/bin/bash"));
        #[cfg(not(windows))]
        cmd.args(["-c", CLAUDE_INSTALLER]);
        #[cfg(windows)]
        let mut cmd = with_login_path(Path::new("powershell"));
        #[cfg(windows)]
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", CLAUDE_INSTALLER]);
        let out = run_for(cmd, Duration::from_secs(600))
            .ok_or("the installer did not finish within 10 minutes")?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let tail = tail[tail.len().saturating_sub(6)..].join("\n");
        if out.status.success() {
            Ok(tail)
        } else {
            Err(format!("the installer failed ({}):\n{tail}", out.status))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Put `cs` on the terminal's PATH: a link in ~/.local/bin (no admin rights
/// needed) to the launcher inside the app. Never replaces a real file.
#[tauri::command]
pub async fn setup_link_cs() -> Result<Value, String> {
    let launcher = PathBuf::from(crate::microbrowser::cs_command());
    if !launcher.is_absolute() {
        return Err("this build has no cs launcher inside the app".into());
    }
    // Windows: add the app's `bin` folder (it holds cs.exe) to the user's PATH.
    #[cfg(windows)]
    {
        let dir = launcher.parent().ok_or("the cs launcher has no folder")?;
        let dir = PathBuf::from(dir.to_string_lossy().replace('/', "\\"));
        windows_path::add(&dir).map_err(|e| format!("{e:#}"))?;
        return Ok(json!({"link": dir, "dir_on_path": true, "added": true}));
    }
    #[allow(unreachable_code)]
    let dir = home().join(".local/bin");
    link_cs(&launcher, &dir).map_err(|e| format!("{e:#}"))?;
    let on_path = std::env::split_paths(cs_session::spawn::login_path()).any(|d| d == dir);
    Ok(json!({"link": dir.join("cs"), "dir_on_path": on_path}))
}

/// The user's PATH as Windows saves it (HKCU\\Environment), which new
/// terminals start with.
#[cfg(windows)]
mod windows_path {
    use std::path::Path;
    use std::process::Command;

    fn same(a: &str, dir: &Path) -> bool {
        let norm = |s: &str| s.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
        !a.trim().is_empty() && norm(a) == norm(&dir.to_string_lossy())
    }

    /// Whether `dir` is in the user's saved PATH.
    pub fn has(dir: &Path) -> bool {
        let mut cmd = Command::new("reg");
        cmd.args(["query", r"HKCU\Environment", "/v", "Path"]);
        let Some(out) = super::run_for(cmd, std::time::Duration::from_secs(5)) else { return false };
        // "    Path    REG_EXPAND_SZ    C:\a;C:\b"
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.split_once("REG_").and_then(|(_, rest)| rest.split_once("    ")))
            .any(|(_, value)| value.split(';').any(|d| same(d, dir)))
    }

    /// Add `dir` to the end of the user's saved PATH, keeping its entries
    /// (and `%VARIABLES%`) as they are, and tell open programs it changed.
    pub fn add(dir: &Path) -> anyhow::Result<()> {
        if has(dir) {
            return Ok(());
        }
        anyhow::ensure!(!dir.to_string_lossy().contains(['\'', ';']), "unusual folder name: {}", dir.display());
        let script = format!(
            "$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true); \
             $old = $k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); \
             $kind = if ($k.GetValueNames() -contains 'Path') {{ $k.GetValueKind('Path') }} else {{ 'ExpandString' }}; \
             $new = (@($old.TrimEnd(';')) + '{dir}' | Where-Object {{ $_ }}) -join ';'; \
             $k.SetValue('Path', $new, $kind); $k.Close(); \
             [Environment]::SetEnvironmentVariable('CS_PATH_CHANGED', '1', 'User'); \
             [Environment]::SetEnvironmentVariable('CS_PATH_CHANGED', $null, 'User')",
            dir = dir.display()
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        let out = super::run_for(cmd, std::time::Duration::from_secs(20))
            .ok_or_else(|| anyhow::anyhow!("PowerShell did not finish"))?;
        anyhow::ensure!(out.status.success(), "couldn't change PATH: {}", String::from_utf8_lossy(&out.stderr).trim());
        anyhow::ensure!(has(dir), "PATH didn't change");
        Ok(())
    }
}

fn link_cs(launcher: &Path, dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let link = dir.join("cs");
    match std::fs::symlink_metadata(&link) {
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&link)?,
        Ok(_) => anyhow::bail!(
            "{} already exists and is not a link; remove it first",
            link.display()
        ),
        Err(_) => {}
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(launcher, &link)?;
    #[cfg(not(unix))]
    anyhow::bail!(
        "putting cs on the PATH from here works on macOS and Linux; on Windows add {} to PATH",
        launcher.parent().unwrap_or(launcher).display()
    );
    #[cfg(unix)]
    Ok(())
}

/// At start-up: when the person had put the command on their PATH under its
/// name from before the rename (a link in `~/.local/bin` named
/// [`cs_core::legacy::CLI`], to the launcher in the app), link `cs` next to it, once. The old link stays: it runs the
/// deprecated alias for now.
pub fn carry_over_cli_link() {
    let launcher = PathBuf::from(crate::microbrowser::cs_command());
    if launcher.is_absolute()
        && let Err(e) = carry_over_cli_link_in(&home().join(".local/bin"), &launcher)
    {
        eprintln!("couldn't link cs next to {}: {e:#}", cs_core::legacy::CLI);
    }
}

fn carry_over_cli_link_in(dir: &Path, launcher: &Path) -> anyhow::Result<bool> {
    let old = dir.join(cs_core::legacy::CLI);
    let Ok(target) = std::fs::read_link(&old) else {
        return Ok(false);
    };
    // Only a link this app made: to a launcher in a `bin` folder next to `cs`.
    let ours = target.file_name() == Some(std::ffi::OsStr::new(cs_core::legacy::CLI))
        && target.parent().is_some_and(|d| d.ends_with("bin") && d.join("cs").exists());
    if !ours || dir.join("cs").symlink_metadata().is_ok() {
        return Ok(false);
    }
    link_cs(launcher, dir)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_link_from_before_the_rename_gets_a_cs_link_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let app_bin = dir.path().join("App/Resources/bin");
        std::fs::create_dir_all(&app_bin).unwrap();
        let (cs, alias) = (app_bin.join("cs"), app_bin.join(cs_core::legacy::CLI));
        std::fs::write(&cs, "").unwrap();
        std::fs::write(&alias, "").unwrap();
        let path = dir.path().join("bin");
        std::fs::create_dir_all(&path).unwrap();
        assert!(!carry_over_cli_link_in(&path, &cs).unwrap(), "nothing linked yet");
        std::os::unix::fs::symlink(&alias, path.join(cs_core::legacy::CLI)).unwrap();
        assert!(carry_over_cli_link_in(&path, &cs).unwrap());
        assert_eq!(std::fs::read_link(path.join("cs")).unwrap(), cs);
        assert_eq!(std::fs::read_link(path.join(cs_core::legacy::CLI)).unwrap(), alias, "the old link stays");
        assert!(!carry_over_cli_link_in(&path, &cs).unwrap(), "only once");
    }

    #[cfg(unix)]
    #[test]
    fn slow_commands_are_stopped() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("5");
        let t = Instant::now();
        assert!(run_for(cmd, Duration::from_millis(200)).is_none());
        assert!(t.elapsed() < Duration::from_secs(2));

        let mut cmd = Command::new("/bin/echo");
        cmd.arg("hi");
        assert_eq!(
            first_line(&run_for(cmd, Duration::from_secs(5)).unwrap().stdout),
            "hi"
        );
    }

    #[test]
    fn windows_versions_are_named_from_the_build() {
        assert_eq!(
            windows_version("\r\nMicrosoft Windows [Version 10.0.26200.7171]\r\n"),
            ("Windows 11 (build 26200)".into(), true)
        );
        assert_eq!(
            windows_version("Microsoft Windows [Version 10.0.19045.5737]"),
            ("Windows 10 (build 19045)".into(), true)
        );
        assert_eq!(
            windows_version("Microsoft Windows [Version 10.0.17134.1]"),
            ("Windows 10 (build 17134)".into(), false)
        );
        assert_eq!(windows_version(""), ("Windows".into(), true));
    }

    #[cfg(unix)]
    #[test]
    fn linking_replaces_links_but_not_files() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, "").unwrap();
        std::fs::write(&b, "").unwrap();
        let bin = dir.path().join("bin");
        link_cs(&a, &bin).unwrap();
        link_cs(&b, &bin).unwrap();
        assert_eq!(std::fs::read_link(bin.join("cs")).unwrap(), b);

        std::fs::remove_file(bin.join("cs")).unwrap();
        std::fs::write(bin.join("cs"), "mine").unwrap();
        assert!(link_cs(&a, &bin).is_err());
        assert_eq!(std::fs::read_to_string(bin.join("cs")).unwrap(), "mine");
    }

    /// What this Mac has: `cargo test -p cs-desktop setup -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_this_macs_status() {
        let status = json!({"macos": macos(), "claude": claude(None), "kiro": kiro(), "chrome": chrome(),
            "docker": docker(), "memory_graph": memory_graph(), "cs": cs()});
        println!("{}", serde_json::to_string_pretty(&status).unwrap());
    }
}
