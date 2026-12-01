//! What differs between macOS/Linux and Windows, kept in one place.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The app's local socket (`live.sock` in the data folder). Windows 10 (1803)
/// and later have Unix domain sockets too.
#[cfg(unix)]
pub use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
pub use uds_windows::{UnixListener, UnixStream};

/// Only this user may read or write `path`. On Windows, files under the
/// user's profile folder are already private to them.
pub fn owner_only(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The file names `name` may have as a program: itself, and on Windows with
/// the usual program extensions (`claude` is `claude.exe`, npm's are `.cmd`).
pub fn program_names(name: &str) -> Vec<String> {
    if cfg!(windows) && Path::new(name).extension().is_none() {
        ["exe", "cmd", "bat", "com"].iter().map(|ext| format!("{name}.{ext}")).chain([name.to_string()]).collect()
    } else {
        vec![name.to_string()]
    }
}

/// Whether `p` is a program that can be run.
pub fn runnable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    p.is_file()
}

/// `program` itself when it is a path, else the first match in `path`'s folders.
pub fn find_program(program: &str, path: &OsStr) -> Option<PathBuf> {
    let names = program_names(program);
    if program.contains('/') || program.contains('\\') {
        let p = PathBuf::from(program);
        return names
            .iter()
            .map(|n| p.with_file_name(Path::new(n).file_name().unwrap_or_default()))
            .find(|p| runnable(p));
    }
    std::env::split_paths(path).flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|p| runnable(p))
}

/// Start `cmd` on its own, so it outlives its parent and gets no signals or
/// console window from it.
pub fn detach(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
    }
}

/// On Windows, start `cmd` without a console window flashing up (the app
/// itself has none). Elsewhere a no-op.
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

/// Stop process `pid` (on Windows with its child processes).
pub fn kill_pid(pid: u32) {
    #[cfg(unix)]
    let _ = Command::new("kill").arg(pid.to_string()).status();
    #[cfg(windows)]
    let _ = no_window(&mut Command::new("taskkill"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Windows has no `HOME`; much of the app and the agents it starts read it.
/// Call first thing in `main`, before any thread starts.
pub fn set_home() {
    #[cfg(windows)]
    if std::env::var_os("HOME").is_none_or(|h| h.is_empty())
        && let Some(profile) = std::env::var_os("USERPROFILE")
    {
        // SAFETY: called at the start of `main`, while there is one thread.
        unsafe { std::env::set_var("HOME", profile) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_programs_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "tool.exe" } else { "tool" };
        let bin = dir.path().join(name);
        std::fs::write(&bin, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(super::find_program("tool", dir.path().as_os_str()), None, "not executable yet");
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(super::find_program("tool", dir.path().as_os_str()), Some(bin.clone()));
        assert_eq!(super::find_program(bin.to_str().unwrap(), "".as_ref()), Some(bin));
        assert_eq!(super::find_program("missing", dir.path().as_os_str()), None);
    }
}
