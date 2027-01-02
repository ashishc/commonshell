//! Room for open files. macOS gives an app 256 at a time, and every agent,
//! terminal, phone link and store uses some. Out of them, the phone can't
//! sync ("Too many open files") until the app restarts.

/// More than the app needs. Also the most macOS accepts when its own limit
/// is "unlimited" (`OPEN_MAX`).
const WANTED: libc::rlim_t = 10_240;

/// Raise this process's limit to `WANTED`, or as near as the system allows.
/// Never lowers it. Returns the limit in force.
pub fn raise_limit() -> std::io::Result<u64> {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: both calls get a valid, initialised `rlimit` that outlives them.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let target = WANTED.min(lim.rlim_max);
    if lim.rlim_cur < target {
        lim.rlim_cur = target;
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(lim.rlim_cur as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the 256 an app gets at launch, opening 400 files fails; after
    /// raising the limit it works. A second call changes nothing. The limit is
    /// the whole process's, so this runs in a process of its own.
    #[test]
    fn opens_more_files_than_macos_allows_at_launch() {
        const ALONE: &str = "CS_TEST_OPEN_FILES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "open_files::tests::opens_more_files_than_macos_allows_at_launch"])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.contains("1 passed"), "{text}");
            return;
        }
        let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) }, 0);
        lim.rlim_cur = 256;
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) }, 0);
        let open = || (0..400).map(|_| std::fs::File::open("/dev/null")).collect::<Result<Vec<_>, _>>();
        assert_eq!(open().unwrap_err().raw_os_error(), Some(libc::EMFILE));

        let now = raise_limit().unwrap();
        assert_eq!(now, WANTED.min(lim.rlim_max) as u64);
        assert_eq!(open().unwrap().len(), 400);
        assert_eq!(raise_limit().unwrap(), now);
    }
}
