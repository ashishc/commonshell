//! The old pathfinder names live here on purpose: they are what older installs wrote.
//!
//! The names Commonshell had before it was renamed, for compatibility: data
//! written by older versions, and older Macs, phones and teammates on the
//! wire. Readers accept these as well as the new names; writers write the new
//! names (except where noted). Everything that still knows an old name refers
//! to it through this module, so it can go once no older version is around.

/// The data folder (`~/.pathfinder`) and the OS keychain service.
pub const APP_NAME: &str = "pathfinder";
/// Overrode the data folder; read when `COMMONSHELL_HOME` isn't set.
pub const HOME_VAR: &str = "PATHFINDER_HOME";
/// The store file in the data folder.
pub const STORE_FILE: &str = "pathfinder.db";
/// The command-line tool, now `cs` (`pf` stays an alias for one release).
pub const CLI: &str = "pf";
/// Commonshell's own MCP server, in session configs and tool names
/// (`mcp__pathfinder__memory_record`, `pathfinder/memory_record`).
pub const MCP_SERVER: &str = "pathfinder";

/// iroh ALPN protocols. Servers accept both; clients offer both.
pub const ALPN_SESSION: &[u8] = b"pathfinder/session/1";
pub const ALPN_SYNC: &[u8] = b"pathfinder/sync/1";
pub const ALPN_PAIR: &[u8] = b"pathfinder/pair/1";
pub const ALPN_TEAM: &[u8] = b"pathfinder/team/1";

/// The ALPN a protocol had before the rename (`commonshell/sync/1` was
/// `pathfinder/sync/1`).
pub fn old_alpn(alpn: &[u8]) -> Option<&'static [u8]> {
    [ALPN_SESSION, ALPN_SYNC, ALPN_PAIR, ALPN_TEAM]
        .into_iter()
        .find(|old| old.strip_prefix(b"pathfinder".as_slice()) == alpn.strip_prefix(b"commonshell".as_slice()))
        .filter(|_| alpn.starts_with(b"commonshell/"))
}

/// The pairing code's prefix (`pf1.<base64>`).
pub const INVITE_PREFIX: &str = "pf1.";
/// A team invite link's prefix.
pub const TEAM_LINK_PREFIX: &str = "pf://team/";
/// The first bytes of a team backup file.
pub const BACKUP_MAGIC: &[u8] = b"PFBK1\n";
/// A team backup file's extension.
pub const BACKUP_EXTENSION: &str = "pfbackup";
/// A team backup's recovery key's prefix (people keep these written down).
pub const RECOVERY_KEY_PREFIX: &str = "pfkey1.";
/// The header `cs serve`'s page sends its token in.
pub const TOKEN_HEADER: &str = "x-pf-token";

/// Domain-separation strings of signed team data. Teammates on older
/// versions verify with these only, so they are still what is signed; readers
/// accept the new strings too, so a later release can switch.
pub const TEAM_GRANT_CONTEXT: &str = "pathfinder-team-grant-v1";
pub const TEAM_ENTRY_CONTEXT: &str = "pathfinder-team-entry-v1";
pub const EPISODE_CONTEXT: &str = "pathfinder-episode-v1";
pub const COLLECTION_CONTEXT: &str = "pathfinder-collection-v1";

/// The actor of the replicated document's first change. Every device must
/// make exactly the same first change (see `replica::genesis`), so this never
/// changes: a new value would split devices into two histories.
pub const GENESIS_ACTOR: &[u8] = b"pathfinder-root\0";

/// The environment variable that replaced an old one: `PF_X` is `CS_X`,
/// `PATHFINDER_X` is `COMMONSHELL_X`.
pub fn new_env_name(old: &str) -> Option<String> {
    if let Some(rest) = old.strip_prefix("PF_").filter(|r| !r.is_empty()) {
        return Some(format!("CS_{rest}"));
    }
    old.strip_prefix("PATHFINDER_").filter(|r| !r.is_empty()).map(|rest| format!("COMMONSHELL_{rest}"))
}

/// Old variables (`PF_*`, `PATHFINDER_*`) that the new name isn't set for, as
/// (new name, value): hooks and MCP servers started by an older version, and
/// people's shells, still set the old names.
pub fn old_env() -> Vec<(String, std::ffi::OsString)> {
    let mut out: Vec<(String, std::ffi::OsString)> = std::env::vars_os()
        .filter_map(|(k, v)| {
            let new = new_env_name(k.to_str()?)?;
            std::env::var_os(&new).is_none().then_some((new, v))
        })
        .collect();
    out.sort();
    out
}

/// Set the new name of each old variable that is set without it (see
/// [`old_env`]), so the rest of the program reads only new names.
///
/// # Safety
/// Changes the process environment: call it first thing in `main`, before any
/// other thread runs.
pub unsafe fn adopt_old_env() {
    for (k, v) in old_env() {
        // SAFETY: the caller guarantees no other thread runs yet.
        unsafe { std::env::set_var(k, v) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_variables_map_to_new_ones() {
        assert_eq!(new_env_name("PF_MEMORY_TOKEN").as_deref(), Some("CS_MEMORY_TOKEN"));
        assert_eq!(new_env_name("PATHFINDER_HOME").as_deref(), Some("COMMONSHELL_HOME"));
        assert_eq!(new_env_name("PF_"), None);
        assert_eq!(new_env_name("PFX"), None);
        assert_eq!(new_env_name("HOME"), None);
    }

    #[test]
    fn each_protocol_has_its_old_name() {
        assert_eq!(old_alpn(b"commonshell/sync/1"), Some(ALPN_SYNC));
        assert_eq!(old_alpn(b"commonshell/session/1"), Some(ALPN_SESSION));
        assert_eq!(old_alpn(b"commonshell/pair/1"), Some(ALPN_PAIR));
        assert_eq!(old_alpn(b"commonshell/team/1"), Some(ALPN_TEAM));
        assert_eq!(old_alpn(b"commonshell/other/1"), None);
        assert_eq!(old_alpn(b"pathfinder/sync/1"), None);
    }

    /// Every device makes the same first change; these bytes may never change.
    #[test]
    fn the_first_changes_actor_is_unchanged() {
        assert_eq!(GENESIS_ACTOR, b"pathfinder-root\0");
    }
}
