//! Pathfinder agent sessions (the ▶ button): Claude with learning memory.
//! Each agent tab gets the local Graphiti MCP server, Pathfinder's MCP server
//! (`memory_record`), and the recall / write-back hooks, all pointing at the
//! `pf` binary next to this app.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pf_memory::sync::Phase;
use pf_memory::{Config, hooks, stack};
use pf_session::{AgentSetup, Manager};

fn pf_bin() -> PathBuf {
    let pf = PathBuf::from(crate::microbrowser::pf_command());
    if pf.is_absolute() {
        return pf;
    }
    // Hooks run from Claude's environment: give them a full path.
    std::env::split_paths(pf_session::spawn::login_path())
        .map(|d| d.join("pf"))
        .find(|p| p.is_file())
        .unwrap_or(pf)
}

/// Write the agent session config and register it with the session manager.
pub fn brief_agent(manager: &Manager) {
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return eprintln!("learning memory is off: {e:#}"),
    };
    let pf = pf_bin();
    let launch = match stack::agent_launch(&cfg, &pf) {
        Ok(l) => l,
        Err(e) => return eprintln!("learning memory is off: {e:#}"),
    };
    manager.set_agent(Some(AgentSetup {
        args: launch.args,
        note: launch.note,
        // A tab can close before Claude Code runs its SessionEnd hook:
        // queue the write-back here too (it runs once either way).
        on_close: Some(Arc::new(move |id, cwd| {
            if hooks::queue_end(&cfg, id, None, Path::new(cwd)).is_ok() {
                hooks::spawn_worker(&cfg, &pf, Phase::End);
            }
        })),
    }));
}

/// Start the local stack in the background. The session does not wait for
/// it: recall falls back to the cached digest until the graph is up.
pub fn ensure_stack() {
    std::thread::spawn(|| {
        let result = Config::load().and_then(|cfg| {
            let r = stack::up(&cfg);
            if let Err(e) = &r {
                hooks::log(&cfg, &format!("stack up: {e:#}"));
            }
            r
        });
        if let Err(e) = result {
            eprintln!("memory stack: {e:#}");
        }
    });
}

/// Team settings, members and the team library, for the Team screen
/// (`pf_library::api`). Network calls are time-bounded; this runs off the IPC thread.
#[tauri::command]
pub async fn team(name: String, args: serde_json::Value) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || pf_library::api::dispatch(&name, &args))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}
