//! Pathfinder agent sessions (the ▶ button): Claude with learning memory.
//! Each agent tab gets Pathfinder's MCP server and the recall / write-back
//! hooks, all pointing at the `pf` binary next to this app. Which of these
//! do anything is picked at run time in Settings → Agent (`pf_memory::features`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pf_memory::sync::Phase;
use pf_memory::{Config, Feature, features, hooks, stack};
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

/// Start the local stack in the background, unless the memory graph is
/// turned off. The session does not wait for it: recall falls back to the
/// cached digest until the graph is up.
pub fn ensure_stack() {
    std::thread::spawn(|| {
        let result = Config::load().and_then(|cfg| {
            if !cfg.features.on(Feature::MemoryGraph) {
                return Ok(());
            }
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

/// Agent features for Settings: `{features: [{name, key, description, on}],
/// overridden: [key]}` (keys set in the app's environment, which win over
/// the saved setting).
#[tauri::command]
pub fn agent_features() -> Result<serde_json::Value, String> {
    let cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    let overridden: Vec<String> = Feature::ALL
        .iter()
        .map(|f| f.key())
        .filter(|k| std::env::var_os(k).is_some())
        .collect();
    Ok(serde_json::json!({"features": cfg.features.to_json(), "overridden": overridden}))
}

/// Turn an agent feature on or off. Hooks and tool calls see it at once;
/// new sessions also get the matching tools and session note.
#[tauri::command]
pub fn agent_set_feature(
    manager: tauri::State<'_, Manager>,
    name: String,
    on: bool,
) -> Result<serde_json::Value, String> {
    let feature = Feature::parse(&name).map_err(|e| format!("{e:#}"))?;
    let cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    features::save(&cfg.env_file, &[(feature, on)]).map_err(|e| format!("{e:#}"))?;
    brief_agent(&manager);
    crate::microbrowser::brief_claude(&manager);
    if feature == Feature::MemoryGraph && on {
        ensure_stack();
    }
    agent_features()
}
