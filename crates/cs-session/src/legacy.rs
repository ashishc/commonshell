//! The old pathfinder names live here on purpose: they are what older installs wrote.
//!
//! The names from before the rename that sessions still meet, as in
//! `cs_core::legacy` (this crate doesn't depend on cs-core; a test checks
//! they agree).

/// The data folder was `~/.pathfinder`.
pub const APP_NAME: &str = "pathfinder";
/// Commonshell's own MCP server, in sessions started before the rename.
pub const MCP_SERVER: &str = "pathfinder";
/// The command-line tool, now `cs` (`pf` stays an alias for one release).
pub const CLI: &str = "pf";

/// The environment variable that replaced an old one: `PF_X` is `CS_X`,
/// `PATHFINDER_X` is `COMMONSHELL_X`.
pub fn new_env_name(old: &str) -> Option<String> {
    if let Some(rest) = old.strip_prefix("PF_").filter(|r| !r.is_empty()) {
        return Some(format!("CS_{rest}"));
    }
    old.strip_prefix("PATHFINDER_").filter(|r| !r.is_empty()).map(|rest| format!("COMMONSHELL_{rest}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_same_names_as_cs_core() {
        use cs_core::legacy as core;
        assert_eq!((super::APP_NAME, super::MCP_SERVER, super::CLI), (core::APP_NAME, core::MCP_SERVER, core::CLI));
        for k in ["PF_AGENT_ENGINE", "PATHFINDER_HOME", "HOME", "PF_"] {
            assert_eq!(super::new_env_name(k), core::new_env_name(k));
        }
    }
}
