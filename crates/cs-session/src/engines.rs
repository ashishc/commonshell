//! Which coding agent a tab runs. Claude Code is the default and runs as it
//! always has (`spawn`). Any other agent runs through the Agent Client
//! Protocol in chat mode (`acp`) and as its own terminal UI in terminal mode.
//!
//! The built-in list can be extended or overridden in settings
//! (`Settings::engines`), so a new ACP agent needs no new code.

use serde::{Deserialize, Serialize};

/// The id of Claude Code, the default engine.
pub const CLAUDE: &str = "claude";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Engine {
    /// Stable id, saved with each tab (`antigravity`, `opencode`, …).
    pub id: String,
    /// What the UI calls it.
    pub label: String,
    /// Command that speaks ACP on stdio (chat mode).
    pub acp: Vec<String>,
    /// Command for its own terminal UI (terminal mode).
    #[serde(default)]
    pub pty: Vec<String>,
    /// The project instructions file it reads, for the note (informational).
    #[serde(default)]
    pub instructions: Option<String>,
}

fn engine(id: &str, label: &str, acp: &[&str], pty: &[&str], instructions: &str) -> Engine {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
    Engine {
        id: id.into(),
        label: label.into(),
        acp: v(acp),
        pty: v(pty),
        instructions: Some(instructions.into()),
    }
}

/// Agents Commonshell knows how to start (besides Claude Code).
pub fn builtin() -> Vec<Engine> {
    vec![
        engine(
            "antigravity",
            "Antigravity",
            &["agy", "acp"],
            &["agy"],
            "AGENTS.md",
        ),
        engine(
            "opencode",
            "OpenCode",
            &["opencode", "acp"],
            &["opencode"],
            "AGENTS.md",
        ),
        engine(
            "kiro",
            "Kiro",
            &["kiro-cli", "acp"],
            &["kiro-cli", "chat"],
            ".kiro/steering",
        ),
        engine(
            "codex",
            "Codex",
            // No ACP mode: `cs codex-acp` bridges ACP to `codex app-server`
            // (see `codex`), on the person's own Codex and its config.
            &["codex", "app-server"],
            &["codex"],
            "AGENTS.md",
        ),
        // xAI's Grok Build: `grok agent stdio` speaks ACP (Zed's ACP registry);
        // it reads AGENTS.md (and CLAUDE.md) per folder.
        engine(
            "grok",
            "Grok",
            &["grok", "agent", "stdio"],
            &["grok"],
            "AGENTS.md",
        ),
    ]
}

/// Built-ins with the settings' engines on top (same id replaces).
pub fn all(custom: &[Engine]) -> Vec<Engine> {
    let mut out = builtin();
    for c in custom {
        match out.iter_mut().find(|e| e.id == c.id) {
            Some(e) => *e = c.clone(),
            None => out.push(c.clone()),
        }
    }
    out
}

pub fn find(custom: &[Engine], id: &str) -> Option<Engine> {
    all(custom).into_iter().find(|e| e.id == id)
}

/// Where `program` is: itself if it is a path that can be run, else the
/// first match on `path`.
pub fn resolve(program: &str, path: &std::ffi::OsStr) -> Option<std::path::PathBuf> {
    let names: Vec<String> = if cfg!(windows) && std::path::Path::new(program).extension().is_none() {
        // `claude` is `claude.exe` on Windows; npm's programs are `.cmd`.
        ["exe", "cmd", "bat", "com"].iter().map(|ext| format!("{program}.{ext}")).chain([program.to_string()]).collect()
    } else {
        vec![program.to_string()]
    };
    let runnable = |p: &std::path::Path| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        p.is_file()
    };
    if program.contains('/') || program.contains('\\') {
        let p = std::path::PathBuf::from(program);
        return names.iter().map(|n| p.with_file_name(std::path::Path::new(n).file_name().unwrap_or_default())).find(|p| runnable(p));
    }
    std::env::split_paths(path).flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|p| runnable(p))
}

/// Whether `program` can be run.
pub fn installed(program: &str, path: &std::ffi::OsStr) -> bool {
    resolve(program, path).is_some()
}

/// An engine as the New-tab menu shows it.
#[derive(Debug, Clone, Serialize)]
pub struct EngineView {
    pub id: String,
    pub label: String,
    pub installed: bool,
}

/// Claude first, then every other engine, each with whether it is installed.
pub fn views(custom: &[Engine], path: &std::ffi::OsStr) -> Vec<EngineView> {
    let mut out = vec![EngineView {
        id: CLAUDE.into(),
        label: "Claude Code".into(),
        installed: true,
    }];
    out.extend(all(custom).into_iter().map(|e| EngineView {
        installed: e.acp.first().is_some_and(|p| installed(p, path)),
        id: e.id,
        label: e.label,
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_engines_add_and_override() {
        let custom = vec![
            engine(
                "kiro",
                "Kiro (v3)",
                &["kiro-cli", "acp", "--agent-engine=v3"],
                &[],
                ".kiro",
            ),
            engine("mine", "Mine", &["/opt/mine", "--acp"], &[], "AGENTS.md"),
        ];
        assert_eq!(find(&custom, "kiro").unwrap().acp[2], "--agent-engine=v3");
        assert_eq!(find(&custom, "mine").unwrap().label, "Mine");
        assert_eq!(find(&custom, "opencode").unwrap().acp, ["opencode", "acp"]);
        assert!(find(&custom, "nope").is_none());
    }

    #[test]
    fn detection_looks_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join(if cfg!(windows) { "opencode.cmd" } else { "opencode" });
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let v = views(&[], dir.path().as_os_str());
        assert_eq!(v[0].id, CLAUDE);
        let find = |id: &str| v.iter().find(|e| e.id == id).unwrap().installed;
        assert!(find("opencode"));
        assert!(!find("antigravity"));
    }
}
