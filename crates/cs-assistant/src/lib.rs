//! CSPA, the Commonshell personal assistant: one window that keeps the
//! person's projects moving. See `docs/cspa-design.md`.
//!
//! - [`gate`]: what a worker may do without the person (`cs gate`).
//! - [`engine`]: the loop that keeps workers going, and notifications.
//! - [`chat`]: what the person types, and the window's calls.
//! - [`store`]: the records, in `assistant.db` on this Mac.
pub mod chat;
pub mod engine;
pub mod gate;
pub mod prompts;
pub mod shell;
pub mod store;

#[cfg(test)]
mod tests {
    /// The records hold what the person said: only they may read the file.
    #[cfg(unix)]
    #[test]
    fn the_records_are_readable_only_by_their_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("assistant.db");
        crate::store::Store::open(&file).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
