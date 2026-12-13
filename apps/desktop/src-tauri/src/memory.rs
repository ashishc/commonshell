//! Commonshell agent sessions (the ▶ button): Claude with learning memory.
//! Each agent tab gets Commonshell's MCP server and the recall / write-back
//! hooks, all pointing at the `cs` binary next to this app. Which of these
//! do anything is picked at run time with `cs agent` (`cs_memory::features`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cs_memory::sync::Phase;
use cs_memory::{Config, Feature, features, hooks, stack};
use cs_session::{AgentSetup, Manager};

fn cs_bin() -> PathBuf {
    let cs = PathBuf::from(crate::microbrowser::cs_command());
    if cs.is_absolute() {
        return cs;
    }
    // Hooks run from Claude's environment: give them a full path.
    cs_core::platform::find_program("cs", cs_session::spawn::login_path()).unwrap_or(cs)
}

/// Write the agent session config and register it with the session manager.
pub fn brief_agent(manager: &Manager) {
    // Settings that save tokens, for Claude tabs that aren't agent sessions
    // (agent sessions get them in their own settings file, below).
    match Config::load().and_then(|c| stack::token_settings_file(&c)) {
        Ok(Some(file)) => manager.set_plain_args(vec!["--settings".into(), file.display().to_string()]),
        Ok(None) => manager.set_plain_args(Vec::new()),
        Err(e) => eprintln!("token settings not written: {e:#}"),
    }
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return eprintln!("learning memory is off: {e:#}"),
    };
    let cs = cs_bin();
    let launch = match stack::agent_launch(&cfg, &cs) {
        Ok(l) => l,
        Err(e) => return eprintln!("learning memory is off: {e:#}"),
    };
    // Other coding agents (ACP) get the same MCP server with each session.
    let mcp = vec![cs_session::acp::McpServer {
        name: "commonshell".into(),
        command: cs.display().to_string(),
        args: vec!["mcp".into()],
    }];
    // Other coding agents have no recall hooks: their first message gets the
    // digest for the task from here.
    let recall_cfg = cfg.clone();
    let recall: cs_session::RecallFn = Arc::new(move |cwd: &str, task: &str| {
        let cfg = Config::load().unwrap_or_else(|_| recall_cfg.clone());
        if !cfg.features.on(Feature::PromptRecall) {
            return None;
        }
        let ledger = cs_memory::Ledger::open(&cfg.ledger_path()).ok()?;
        let project = cs_memory::project_name(Path::new(cwd));
        cs_memory::recall::digest(&cfg, &ledger, &project, task, "task", &[])
            .ok()
            .map(|d| d.text)
            .filter(|t| !t.trim().is_empty())
    });
    manager.set_agent(Some(AgentSetup {
        args: launch.args,
        note: launch.note,
        mcp,
        recall: Some(recall),
        // A tab can close before Claude Code runs its SessionEnd hook:
        // queue the write-back here too (it runs once either way).
        on_close: Some(Arc::new(move |id, cwd| {
            // The settings now, not at app start (write-back may be off since).
            let cfg = Config::load().unwrap_or_else(|_| cfg.clone());
            if hooks::queue_end(&cfg, id, None, Path::new(cwd)).is_ok() {
                hooks::spawn_worker(&cfg, &cs, Phase::End);
            }
        })),
    }));
    // Only for people who have Antigravity: don't create ~/.gemini for the others.
    if cs_session::antigravity::config_dir().is_some_and(|d| d.parent().is_some_and(|p| p.exists())) {
        manager.install_antigravity_plugin();
    }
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
/// (`cs_library::api`). Network calls are time-bounded; this runs off the IPC thread.
#[tauri::command]
pub async fn team(name: String, args: serde_json::Value) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || cs_library::api::dispatch(&name, &args))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// In-memory cache of the Knowledge summary, keyed on the ledger fingerprint
/// so reopening Settings → Knowledge or switching tabs is instant when nothing
/// changed. The mutex also coalesces concurrent desktop/phone calls.
static KNOWLEDGE_LAST: std::sync::Mutex<Option<(String, serde_json::Value)>> = std::sync::Mutex::new(None);

/// What the agents have learned, for Settings → Knowledge (`cs_memory::knowledge`).
/// Upkeep runs only if the ledger changed since the last upkeep.
#[tauri::command]
pub async fn knowledge() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(knowledge_now)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

pub fn knowledge_now() -> anyhow::Result<serde_json::Value> {
    let mut guard = KNOWLEDGE_LAST.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = Config::load()?;
    let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
    if let Err(e) = cs_memory::maintain::run_if_needed(&ledger) {
        hooks::log(&cfg, &format!("knowledge: upkeep: {e:#}"));
    }
    let fp = cs_memory::knowledge::fingerprint(&ledger)?;
    if let Some((cached_fp, v)) = guard.as_ref()
        && *cached_fp == fp
    {
        return Ok(v.clone());
    }
    let v = cs_memory::knowledge::summary(&ledger)?;
    *guard = Some((fp, v.clone()));
    Ok(v)
}

/// How long a token report is reused for background polls (incremental file
/// caching makes refreshes cheap too, and the mutex coalesces concurrent calls).
const USAGE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

static USAGE_LAST: std::sync::Mutex<Option<(std::time::Instant, serde_json::Value)>> = std::sync::Mutex::new(None);

/// Token use for Settings → Knowledge → Token use (`cs_memory::tokens`): what the
/// agent sessions cost in context, cache hits, and the lookups Commonshell saved.
#[tauri::command]
pub async fn usage(force: Option<bool>) -> Result<serde_json::Value, String> {
    let force = force.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || usage_now(force))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn usage_now(force: bool) -> anyhow::Result<serde_json::Value> {
    // Hold the mutex across the scan so simultaneous callers (TitleBar,
    // DashboardStrip, SavingsChip, Phone) coalesce into one incremental scan.
    let mut guard = USAGE_LAST.lock().unwrap_or_else(|e| e.into_inner());
    if !force
        && let Some((at, v)) = guard.as_ref()
        && at.elapsed() < USAGE_TTL
    {
        return Ok(v.clone());
    }
    let cfg = Config::load()?;
    let projects = cs_memory::tokens::projects_dir().ok_or_else(|| anyhow::anyhow!("no home folder"))?;
    let short = stack::short_cache_by_default();
    let ids = if short {
        cs_core::config::data_dir()
            .map(|d| cs_session::claude_tab_ids(&d))
            .unwrap_or_default()
    } else {
        Default::default()
    };
    let cache_path = cfg.home.join("cache").join("token-tallies.json");
    let cache_ids = if short && !ids.is_empty() { Some(&ids) } else { None };
    let (report, cs_by_day, cs_total) = cs_memory::tokens::report_cached(
        &projects,
        &[&cfg.home.join("usage.jsonl")],
        Some(&cache_path),
        cache_ids,
        |_| true,
    );
    let mut v = cs_memory::tokens::to_json(&report, 15);
    // Lookups answered from research (no search ran) and memory-reuse events
    // (recalls, searches, failure hints), read from the learning ledger.
    let (reuse, memory_events) = cs_memory::Ledger::open(&cfg.ledger_path())
        .map(|l| {
            let r = cs_memory::research::stats(&l).unwrap_or_default();
            let m = cs_memory::knowledge::reuse_event_stats(&l).unwrap_or_default();
            (r, m)
        })
        .unwrap_or_default();
    // Recorded `.side` test runs from commonshell.db (if present on this Mac).
    let side_runs = cs_core::config::store_path()
        .ok()
        .filter(|p| p.exists())
        .and_then(|p| cs_core::store::Store::open(&p).ok())
        .and_then(|s| s.side_run_stats().ok())
        .unwrap_or_default();
    let today_day = cs_memory::tokens::local_day(chrono::Utc::now());
    let today_cache = cs_by_day.get(&today_day).copied().unwrap_or_default();
    let total_inputs = cs_memory::tokens::SavingsInputs {
        memory_reuses: memory_events.total,
        side_runs: side_runs.total,
        answered_lookups: reuse.answers + reuse.skips,
        cache_saved_tokens: cs_total.saved(),
        warm_hits: cs_total.warm_hits,
    };
    let today_inputs = cs_memory::tokens::SavingsInputs {
        memory_reuses: memory_events.by_day.get(&today_day).copied().unwrap_or(0),
        side_runs: side_runs.by_day.get(&today_day).copied().unwrap_or(0),
        answered_lookups: reuse.saved_by_day.get(&today_day).copied().unwrap_or(0),
        cache_saved_tokens: today_cache.saved(),
        warm_hits: today_cache.warm_hits,
    };
    apply_savings(&mut v, short, total_inputs, today_inputs);
    *guard = Some((std::time::Instant::now(), v.clone()));
    Ok(v)
}

/// Apply the estimated tokens-saved breakdown to `total` and `today`:
/// memory-reuse events (`episode_uses`), `.side` test runs (`test_runs`),
/// lookups answered from memory (`research::stats`), and measured warm-cache
/// savings (`CacheSaving`, counted only where Claude Code defaults to 5 min).
fn apply_savings(
    v: &mut serde_json::Value,
    short: bool,
    total: cs_memory::tokens::SavingsInputs,
    today: cs_memory::tokens::SavingsInputs,
) {
    v["total"]["short_cache_default"] = serde_json::json!(short);
    for (key, inputs) in [("today", today), ("total", total)] {
        let s = inputs.estimate();
        v[key]["memory_reuses"] = serde_json::json!(s.memory_reuses);
        v[key]["memory_saved_tokens"] = serde_json::json!(s.memory_saved_tokens);
        v[key]["side_runs"] = serde_json::json!(s.side_runs);
        v[key]["side_saved_tokens"] = serde_json::json!(s.side_saved_tokens);
        v[key]["answered"] = serde_json::json!(s.answered_lookups);
        v[key]["lookup_saved_tokens"] = serde_json::json!(s.lookup_saved_tokens);
        v[key]["warm_hits"] = serde_json::json!(s.warm_hits);
        v[key]["cache_saved_tokens"] = serde_json::json!(s.cache_saved_tokens);
        v[key]["saved_est_tokens"] = serde_json::json!(s.saved_est_tokens);
    }
}

/// The memory settings the app can change, with their current values.
/// `overridden` names those set in the environment, which win over the file.
fn settings_now() -> anyhow::Result<serde_json::Value> {
    let cfg = Config::load()?;
    let mut out = serde_json::Map::new();
    for (name, key, values) in cs_memory::config::SETTINGS {
        let value = match *name {
            "research_reuse" => cfg.research_reuse.as_str().to_string(),
            _ => cs_memory::llm::summary_model(),
        };
        out.insert(
            (*name).into(),
            serde_json::json!({"value": value, "values": values, "env": key, "overridden": std::env::var_os(key).is_some()}),
        );
    }
    Ok(serde_json::Value::Object(out))
}

#[tauri::command]
pub async fn memory_settings() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(settings_now)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// Save one memory setting. Hooks read the settings file each time they run,
/// so the change applies to every session at once.
#[tauri::command]
pub async fn memory_set(name: String, value: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || memory_save(&name, &value))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn memory_save(name: &str, value: &str) -> anyhow::Result<serde_json::Value> {
    let cfg = Config::load()?;
    cs_memory::config::save_setting(&cfg.env_file, name, value)?;
    settings_now()
}

/// The learning-memory calls from a phone (`cs_remote`): the same answers as
/// the desktop's own screens, read from the same store. Mobile callers may
/// request slim summaries (`view: "summary"`) and load graph/node details on tap.
pub fn remote(name: &str, args: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    match name {
        "knowledge" => {
            if args["view"].as_str() == Some("summary") {
                let cfg = Config::load()?;
                let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
                return cs_memory::knowledge::summary_compact(&ledger);
            }
            knowledge_now()
        }
        "knowledge_graph" => {
            let cfg = Config::load()?;
            let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
            if let Some(q) = args["q"].as_str() {
                return cs_memory::knowledge::search_graph(&ledger, q);
            }
            if args["slim"].as_bool() == Some(true) {
                return cs_memory::knowledge::graph_slim(&ledger);
            }
            let full = cs_memory::knowledge::summary(&ledger)?;
            Ok(full["graph"].clone())
        }
        "knowledge_node" => {
            let cfg = Config::load()?;
            let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
            cs_memory::knowledge::node_detail(&ledger, args["id"].as_str().unwrap_or_default())
        }
        "usage" => {
            let v = usage_now(args["force"].as_bool().unwrap_or(false))?;
            if args["view"].as_str() == Some("summary") {
                return Ok(serde_json::json!({
                    "total": v["total"],
                    "today": v["today"],
                    "days": [],
                    "tabs": [],
                    "summary_only": true,
                }));
            }
            Ok(v)
        }
        "memory_settings" => settings_now(),
        "memory_set" => memory_save(
            args["name"].as_str().unwrap_or_default(),
            args["value"].as_str().unwrap_or_default(),
        ),
        "client_log" => client_log(args),
        other => anyhow::bail!("`{other}` is not a learning-memory call"),
    }
}

/// Most a phone's diagnostics file grows to before it starts over.
const CLIENT_LOG_MAX: u64 = 4 << 20;

/// The phone web app's diagnostics (`src/diag.ts`): one JSON line per event,
/// tagged with the phone's build and page load, appended to
/// `<memory home>/logs/pwa-diag.jsonl` so they can be read on the Mac.
fn client_log(args: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    use std::io::Write;
    let cfg = Config::load()?;
    let dir = cfg.home.join("logs");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("pwa-diag.jsonl");
    if std::fs::metadata(&path).map(|m| m.len() > CLIENT_LOG_MAX).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("pwa-diag.1.jsonl"));
    }
    let lines = args["lines"].as_array().cloned().unwrap_or_default();
    let mut out = String::new();
    for line in lines.iter().take(1000) {
        let mut line = line.clone();
        if let Some(obj) = line.as_object_mut() {
            for key in ["build", "page", "device"] {
                obj.insert(key.into(), args[key].clone());
            }
        }
        out.push_str(&line.to_string());
        out.push('\n');
    }
    std::fs::OpenOptions::new().create(true).append(true).open(&path)?.write_all(out.as_bytes())?;
    Ok(serde_json::json!({ "written": lines.len().min(1000), "path": path }))
}

/// How often the saved features are checked for changes made elsewhere
/// (`cs agent` in a terminal).
const FEATURES_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// Keep new sessions in step with the features, however they were changed:
/// their tools and notes are set when they start, from what is briefed here.
/// Learning-memory upkeep every hour while the app runs (merge duplicates,
/// flag stale learnings, group topics, drop old research), off the UI thread.
pub fn spawn_upkeep() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60 * 60));
            if let Ok(cfg) = Config::load()
                && let Ok(ledger) = cs_memory::Ledger::open(&cfg.ledger_path())
                && let Err(e) = cs_memory::maintain::run(&ledger)
            {
                hooks::log(&cfg, &format!("upkeep: {e:#}"));
            }
        }
    });
}

pub fn watch_features(manager: Manager) {
    std::thread::spawn(move || {
        let mut last = Config::load().map(|c| c.features).ok();
        loop {
            std::thread::sleep(FEATURES_EVERY);
            let now = Config::load().map(|c| c.features).ok();
            if now.is_some() && now != last {
                brief_agent(&manager);
                crate::microbrowser::brief_claude(&manager);
                last = now;
            }
        }
    });
}

fn features_json() -> Result<serde_json::Value, String> {
    let cfg = Config::load().map_err(|e| format!("{e:#}"))?;
    let overridden: Vec<String> = Feature::ALL
        .iter()
        .map(|f| f.key())
        .filter(|k| std::env::var_os(k).is_some())
        .collect();
    Ok(serde_json::json!({"features": cfg.features.to_json(), "overridden": overridden}))
}

/// Agent features for Settings: `{features: [{name, key, description, on}],
/// overridden: [key]}` (keys set in the app's environment, which win over
/// the saved setting).
#[tauri::command]
pub async fn agent_features() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(features_json)
        .await
        .map_err(|e| e.to_string())?
}

/// Turn an agent feature on or off. Hooks and tool calls see it at once;
/// new sessions also get the matching tools and session note. Turning the
/// memory graph on starts its stack; turning it off stops it.
#[tauri::command]
pub async fn agent_set_feature(
    manager: tauri::State<'_, Manager>,
    name: String,
    on: bool,
) -> Result<serde_json::Value, String> {
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let feature = Feature::parse(&name).map_err(|e| format!("{e:#}"))?;
        let cfg = Config::load().map_err(|e| format!("{e:#}"))?;
        features::save(&cfg.env_file, &[(feature, on)]).map_err(|e| format!("{e:#}"))?;
        brief_agent(&manager);
        crate::microbrowser::brief_claude(&manager);
        if feature == Feature::MemoryGraph {
            if on {
                ensure_stack();
            } else {
                std::thread::spawn(move || {
                    if let Err(e) = stack::down(&cfg) {
                        hooks::log(&cfg, &format!("stack down: {e:#}"));
                    }
                });
            }
        }
        features_json()
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_savings_combines_memory_reuses_side_runs_lookups_and_cache() {
        let mut v = serde_json::json!({ "total": {}, "today": {} });
        let saving = cs_memory::tokens::CacheSaving { warm_hits: 1, warm_tokens: 1000, write_1h: 0 };
        let total_inputs = cs_memory::tokens::SavingsInputs {
            memory_reuses: 100,
            side_runs: 40,
            answered_lookups: 5,
            cache_saved_tokens: saving.saved(),
            warm_hits: saving.warm_hits,
        };
        let today_inputs = cs_memory::tokens::SavingsInputs {
            memory_reuses: 10,
            side_runs: 4,
            answered_lookups: 2,
            cache_saved_tokens: saving.saved(),
            warm_hits: saving.warm_hits,
        };
        apply_savings(&mut v, true, total_inputs, today_inputs);
        let mem = cs_memory::tokens::MEMORY_REUSE_TOKENS;
        let side = cs_memory::tokens::SIDE_TEST_TOKENS;
        let lookup = cs_memory::tokens::LOOKUP_TOKENS;
        assert_eq!(v["today"]["memory_reuses"], 10);
        assert_eq!(v["today"]["memory_saved_tokens"], 10 * mem);
        assert_eq!(v["today"]["side_runs"], 4);
        assert_eq!(v["today"]["side_saved_tokens"], 4 * side);
        assert_eq!(v["today"]["answered"], 2);
        assert_eq!(v["today"]["lookup_saved_tokens"], 2 * lookup);
        assert_eq!(v["today"]["cache_saved_tokens"], saving.saved());
        assert_eq!(v["today"]["saved_est_tokens"], 10 * mem + 4 * side + 2 * lookup + saving.saved());
        assert_eq!(v["total"]["memory_reuses"], 100);
        assert_eq!(v["total"]["side_runs"], 40);
        assert_eq!(v["total"]["answered"], 5);
        assert_eq!(v["total"]["saved_est_tokens"], 100 * mem + 40 * side + 5 * lookup + saving.saved());
        assert_eq!(v["total"]["short_cache_default"], true);
    }
}
