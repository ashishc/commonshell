//! One app per data folder. Two copies sharing the data folder fight over its
//! `live.sock`: the second removes and rebinds it, then quits, and the first is
//! left listening on nothing, so `pf test --shared-browser` and notifications
//! stop working (it happened at login after a reboot). The first copy holds a
//! lock on `app.lock` in the data folder for as long as it runs; a second copy
//! asks it to show its window and exits before touching anything.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::Path;

/// Take the lock and keep it for the life of the app, or `None` when another
/// copy holds it. The lock goes away with the process, even after a crash.
pub fn claim(dir: &Path) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(dir)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("app.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Ask the copy that holds the lock to show its window (best effort).
pub fn hand_off(live_sock: &Path) {
    if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(live_sock) {
        let _ = writeln!(stream, "{}", serde_json::json!({"type": "show"}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_copy_holds_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let first = claim(dir.path()).unwrap();
        assert!(first.is_some(), "the first copy takes the lock");
        assert!(claim(dir.path()).unwrap().is_none(), "a second copy can't");
        drop(first);
        assert!(claim(dir.path()).unwrap().is_some(), "free again once the first copy is gone");
    }
}
