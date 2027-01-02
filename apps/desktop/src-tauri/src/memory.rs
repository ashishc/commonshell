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
    manager.set_cs(cs_bin());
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

/// Delete a learning (Settings → Knowledge): from this machine, and from the
/// team at the next sync when it is yours or you are a team admin.
#[tauri::command]
pub async fn memory_delete(id: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let cfg = Config::load()?;
        let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
        let (e, reach) = cs_memory::forget::delete(&ledger, &id)?;
        // The Knowledge summary is cached on a ledger fingerprint: drop it so the next read is fresh.
        *KNOWLEDGE_LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(serde_json::json!({"deleted": e.uuid, "result": reach.describe(&e)}))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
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
    let savings_history_path = cfg.home.join("savings-history.json");
    let cache_ids = if short && !ids.is_empty() { Some(&ids) } else { None };
    let store_path = cs_core::config::store_path().ok();
    let today_day = cs_memory::tokens::local_day(chrono::Utc::now());
    let (v, all_sources_ok) = build_usage_from_paths(
        &projects,
        &cfg.home.join("usage.jsonl"),
        &cache_path,
        &cfg.ledger_path(),
        store_path.as_deref(),
        &savings_history_path,
        short,
        cache_ids,
        &today_day,
    );
    // Only cache when every live store was readable; if a DB was transiently
    // locked during startup, we still returned persisted history above and will
    // retry the live read on the next request.
    if all_sources_ok {
        *guard = Some((std::time::Instant::now(), v.clone()));
    }
    Ok(v)
}

#[allow(clippy::too_many_arguments)]
fn build_usage_from_paths(
    projects: &Path,
    usage_jsonl: &Path,
    cache_path: &Path,
    ledger_path: &Path,
    store_path: Option<&Path>,
    savings_history_path: &Path,
    short: bool,
    cache_ids: Option<&std::collections::HashSet<String>>,
    today_day: &str,
) -> (serde_json::Value, bool) {
    let (report, cs_by_day, _cs_total) = cs_memory::tokens::report_cached(
        projects,
        &[usage_jsonl],
        Some(cache_path),
        cache_ids,
        |_| true,
    );
    let mut v = cs_memory::tokens::to_json(&report, 15);
    let mut all_sources_ok = true;

    // Lookups answered from research (no search ran) and memory-reuse events
    // (recalls, searches, failure hints), read from the learning ledger.
    let (reuse, memory_events) = if ledger_path.exists() {
        match cs_memory::Ledger::open(ledger_path) {
            Ok(l) => {
                let r = match cs_memory::research::stats(&l) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("usage: research stats read failed: {e:#}");
                        all_sources_ok = false;
                        Default::default()
                    }
                };
                let m = match cs_memory::knowledge::reuse_event_stats(&l) {
                    Ok(m) => m,
                    Err(e) => {
                        eprintln!("usage: memory reuse stats read failed: {e:#}");
                        all_sources_ok = false;
                        Default::default()
                    }
                };
                (r, m)
            }
            Err(e) => {
                eprintln!("usage: ledger open failed: {e:#}");
                all_sources_ok = false;
                Default::default()
            }
        }
    } else {
        Default::default()
    };

    // Recorded `.side` test runs from commonshell.db (if present on this machine).
    let side_runs = match store_path.filter(|p| p.exists()) {
        Some(p) => match cs_core::store::Store::open(p).and_then(|s| s.side_run_stats()) {
            Ok(stats) => stats,
            Err(e) => {
                eprintln!("usage: store side_run_stats read failed: {e:#}");
                all_sources_ok = false;
                Default::default()
            }
        },
        None => Default::default(),
    };

    let mut live_by_day: std::collections::BTreeMap<String, cs_memory::tokens::SavingsInputs> =
        std::collections::BTreeMap::new();
    for (day, n) in &memory_events.by_day {
        live_by_day.entry(day.clone()).or_default().memory_reuses += *n;
    }
    for (day, n) in &side_runs.by_day {
        live_by_day.entry(day.clone()).or_default().side_runs += *n;
    }
    for (day, n) in &reuse.saved_by_day {
        live_by_day.entry(day.clone()).or_default().answered_lookups += *n;
    }
    for (day, cs) in &cs_by_day {
        let entry = live_by_day.entry(day.clone()).or_default();
        entry.cache_saved_tokens = entry.cache_saved_tokens.saturating_add(cs.saved());
        entry.warm_hits = entry.warm_hits.saturating_add(cs.warm_hits);
    }

    // Load durable per-day savings history from disk, backfill/merge live counts
    // monotonically, and persist atomically so totals and per-day history survive
    // app/PC restarts, transient startup DB locks, and transcript cleanup.
    let mut history = cs_memory::tokens::SavingsHistory::load(savings_history_path);
    let changed = history.merge_live(
        &live_by_day,
        cs_memory::tokens::current_tz_offset(),
        all_sources_ok,
    );
    if (changed || (!savings_history_path.exists() && !history.by_day.is_empty()))
        && let Err(e) = history.save(savings_history_path)
    {
        eprintln!("usage: savings history save failed: {e:#}");
    }

    apply_savings(&mut v, short, &history, today_day);
    (v, all_sources_ok)
}

fn write_savings_breakdown(target: &mut serde_json::Value, inputs: cs_memory::tokens::SavingsInputs) {
    let s = inputs.estimate();
    target["memory_reuses"] = serde_json::json!(s.memory_reuses);
    target["memory_saved_tokens"] = serde_json::json!(s.memory_saved_tokens);
    target["side_runs"] = serde_json::json!(s.side_runs);
    target["side_saved_tokens"] = serde_json::json!(s.side_saved_tokens);
    target["answered"] = serde_json::json!(s.answered_lookups);
    target["lookup_saved_tokens"] = serde_json::json!(s.lookup_saved_tokens);
    target["warm_hits"] = serde_json::json!(s.warm_hits);
    target["cache_saved_tokens"] = serde_json::json!(s.cache_saved_tokens);
    target["saved_est_tokens"] = serde_json::json!(s.saved_est_tokens);
}

/// Apply the estimated tokens-saved breakdown to `total`, `today`, and every
/// day in `days`: memory-reuse events (`episode_uses`), `.side` test runs
/// (`test_runs`), lookups answered from memory (`research::stats`), and
/// measured warm-cache savings (`CacheSaving`, counted only where Claude Code
/// defaults to 5 min).
fn apply_savings(
    v: &mut serde_json::Value,
    short: bool,
    history: &cs_memory::tokens::SavingsHistory,
    today_day: &str,
) {
    v["total"]["short_cache_default"] = serde_json::json!(short);
    write_savings_breakdown(&mut v["today"], history.day(today_day));
    write_savings_breakdown(&mut v["total"], history.total());

    let mut days_map: std::collections::BTreeMap<String, serde_json::Value> =
        std::collections::BTreeMap::new();
    if let Some(arr) = v["days"].as_array() {
        for item in arr {
            if let Some(day) = item["day"].as_str() {
                days_map.insert(day.to_string(), item.clone());
            }
        }
    }
    for day in history.by_day.keys() {
        if day == "unknown" {
            continue;
        }
        days_map
            .entry(day.clone())
            .or_insert_with(|| cs_memory::tokens::empty_day_json(day));
    }
    for (day, item) in &mut days_map {
        write_savings_breakdown(item, history.day(day));
    }
    v["days"] = serde_json::Value::Array(days_map.into_values().collect());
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
    use std::collections::BTreeMap;

    #[test]
    fn apply_savings_populates_total_today_and_per_day_including_zero_early_days() {
        let mut v = serde_json::json!({
            "total": {},
            "today": {},
            "days": [
                { "day": "2026-12-10", "context": 50_000, "requests": 5, "saved_est_tokens": 0 },
                { "day": "2026-12-12", "context": 120_000, "requests": 10, "saved_est_tokens": 0 },
            ]
        });
        let saving = cs_memory::tokens::CacheSaving { warm_hits: 1, warm_tokens: 1000, write_1h: 0 };
        let mut history = cs_memory::tokens::SavingsHistory::default();
        let mut live = BTreeMap::new();
        live.insert(
            "2026-12-12".into(),
            cs_memory::tokens::SavingsInputs {
                memory_reuses: 10,
                side_runs: 4,
                answered_lookups: 2,
                cache_saved_tokens: saving.saved(),
                warm_hits: saving.warm_hits,
            },
        );
        // A day with savings events but no Claude transcript still appears in `days` with 0 context.
        live.insert(
            "2026-12-13".into(),
            cs_memory::tokens::SavingsInputs {
                memory_reuses: 3,
                side_runs: 2,
                answered_lookups: 1,
                cache_saved_tokens: 0,
                warm_hits: 0,
            },
        );
        history.merge_live(&live, cs_memory::tokens::current_tz_offset(), true);

        apply_savings(&mut v, true, &history, "2026-12-13");

        let mem = cs_memory::tokens::MEMORY_REUSE_TOKENS;
        let side = cs_memory::tokens::SIDE_TEST_TOKENS;
        let lookup = cs_memory::tokens::LOOKUP_TOKENS;

        assert_eq!(v["total"]["short_cache_default"], true);
        assert_eq!(v["today"]["memory_reuses"], 3);
        assert_eq!(v["today"]["side_runs"], 2);
        assert_eq!(v["today"]["answered"], 1);
        assert_eq!(v["today"]["saved_est_tokens"], 3 * mem + 2 * side + lookup);

        assert_eq!(v["total"]["memory_reuses"], 13);
        assert_eq!(v["total"]["side_runs"], 6);
        assert_eq!(v["total"]["answered"], 3);
        assert_eq!(
            v["total"]["saved_est_tokens"],
            13 * mem + 6 * side + 3 * lookup + saving.saved()
        );

        let days = v["days"].as_array().unwrap();
        assert_eq!(days.len(), 3);
        assert_eq!(days[0]["day"], "2026-12-10");
        assert_eq!(days[0]["context"], 50_000);
        assert_eq!(days[0]["saved_est_tokens"], 0, "early day with no savings events stays 0 honestly");
        assert_eq!(days[1]["day"], "2026-12-12");
        assert_eq!(days[1]["context"], 120_000);
        assert_eq!(days[1]["saved_est_tokens"], 10 * mem + 4 * side + 2 * lookup + saving.saved());
        assert_eq!(days[2]["day"], "2026-12-13");
        assert_eq!(days[2]["context"], 0);
        assert_eq!(days[2]["saved_est_tokens"], 3 * mem + 2 * side + lookup);
    }

    #[test]
    fn usage_persists_totals_and_per_day_history_across_simulated_restart_and_db_fault() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        let proj = projects.join("demo");
        std::fs::create_dir_all(&proj).unwrap();
        let usage_jsonl = dir.path().join("usage.jsonl");
        let cache_path = dir.path().join("cache/token-tallies.json");
        let ledger_path = dir.path().join("ledger.db");
        let store_path = dir.path().join("commonshell.db");
        let history_path = dir.path().join("savings-history.json");

        // Day 1 (early day): transcript only, no savings events.
        let t_day1 = "2026-12-10T18:00:00Z";
        let t_day2 = "2026-12-12T18:00:00Z";
        let day1 = cs_memory::tokens::local_day(t_day1.parse().unwrap());
        let day2 = cs_memory::tokens::local_day(t_day2.parse().unwrap());
        let today = cs_memory::tokens::local_day(chrono::Utc::now());

        let line = |id: &str, at: &str, read: u64| {
            serde_json::json!({
                "type": "assistant",
                "requestId": id,
                "timestamp": at,
                "message": {"usage": {"input_tokens": 100, "cache_creation_input_tokens": 900, "cache_read_input_tokens": read}}
            })
            .to_string()
        };
        std::fs::write(
            proj.join("tab1.jsonl"),
            format!("{}\n{}\n", line("r1", t_day1, 9000), line("r2", t_day2, 19000)),
        )
        .unwrap();

        // Pre-existing recorded history in ledger.db (memory reuse + research skip) and commonshell.db (.side runs).
        {
            let ledger = cs_memory::Ledger::open(&ledger_path).unwrap();
            cs_memory::knowledge::record_uses(&ledger, &["u1".into(), "u2".into()], "recall").unwrap();
            let research = cs_memory::research::Research {
                id: "s1:q1".into(),
                session: "s1".into(),
                project: Some("demo".into()),
                question: "how to build".into(),
                queries: vec!["how to build".into()],
                sources: vec!["https://example.test".into()],
                conclusion: "run cargo build".into(),
                created_at: t_day2.into(),
                fetched_at: Some(t_day2.into()),
                learning: String::new(),
            };
            let learned = cs_memory::learnlog::append_at(
                &ledger,
                t_day2,
                cs_memory::learnlog::Scope::Project,
                cs_memory::learnlog::Body::Learned {
                    learning: cs_memory::learnlog::Learning::Research(research),
                },
            )
            .unwrap();
            cs_memory::learnlog::append_at(
                &ledger,
                t_day2,
                cs_memory::learnlog::Scope::Project,
                cs_memory::learnlog::Body::Served {
                    learning: learned.id,
                    session: Some("s1".into()),
                    mode: "skip".into(),
                    query: Some("how to build".into()),
                },
            )
            .unwrap();

            let mut store = cs_core::store::Store::open(&store_path).unwrap();
            let ep = store
                .record_episode(&cs_core::learn::NewEpisode {
                    kind: cs_core::learn::EpisodeKind::WebTest,
                    goal_id: None,
                    task_id: None,
                    outcome: cs_core::learn::EpisodeOutcome::Pass,
                    summary: "side run".into(),
                    embed_text: String::new(),
                    details: serde_json::json!({}),
                    duration_secs: None,
                    patterns_used: Vec::new(),
                })
                .unwrap();
            store
                .record_test_run(&cs_core::webtest::TestRun {
                    id: "run-1".into(),
                    url: "https://example.test".into(),
                    verify: "check".into(),
                    name: "smoke".into(),
                    status: "pass".into(),
                    side_path: Some(PathBuf::from("tests/smoke.side")),
                    task_id: None,
                    outcome: cs_core::webtest::RunOutcome {
                        passed: true,
                        steps: Vec::new(),
                        console_errors: Vec::new(),
                        network_failures: Vec::new(),
                        screenshots: Vec::new(),
                        final_url: String::new(),
                        title: String::new(),
                        log: Vec::new(),
                    },
                    visual: None,
                    episode_id: ep,
                    created_at: t_day2.parse().unwrap(),
                })
                .unwrap();
        }

        // First load (upgrade backfill: savings-history.json does not exist yet).
        assert!(!history_path.exists());
        let (first, ok1) = build_usage_from_paths(
            &projects,
            &usage_jsonl,
            &cache_path,
            &ledger_path,
            Some(&store_path),
            &history_path,
            false,
            None,
            &today,
        );
        assert!(ok1);
        assert!(history_path.exists(), "savings history must be persisted to disk");
        let expected_total = cs_memory::tokens::MEMORY_REUSE_TOKENS
            + cs_memory::tokens::SIDE_TEST_TOKENS
            + cs_memory::tokens::LOOKUP_TOKENS;
        assert_eq!(first["total"]["saved_est_tokens"], expected_total);
        assert_eq!(first["today"]["saved_est_tokens"], cs_memory::tokens::MEMORY_REUSE_TOKENS);

        // Simulate PC/app restart: clear in-memory caches and reload fresh from disk.
        cs_memory::tokens::clear_mem_cache();
        *USAGE_LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;

        let (after_restart, ok2) = build_usage_from_paths(
            &projects,
            &usage_jsonl,
            &cache_path,
            &ledger_path,
            Some(&store_path),
            &history_path,
            false,
            None,
            &today,
        );
        assert!(ok2);
        assert_eq!(after_restart["total"]["saved_est_tokens"], expected_total);
        assert_eq!(after_restart["today"]["saved_est_tokens"], cs_memory::tokens::MEMORY_REUSE_TOKENS);
        let days = after_restart["days"].as_array().unwrap();
        let d1 = days.iter().find(|d| d["day"] == day1).unwrap();
        let d2 = days.iter().find(|d| d["day"] == day2).unwrap();
        let dt = days.iter().find(|d| d["day"] == today).unwrap();
        assert_eq!(d1["saved_est_tokens"], 0, "early day has zero savings honestly");
        assert_eq!(
            d2["saved_est_tokens"],
            cs_memory::tokens::SIDE_TEST_TOKENS + cs_memory::tokens::LOOKUP_TOKENS
        );
        assert_eq!(dt["saved_est_tokens"], cs_memory::tokens::MEMORY_REUSE_TOKENS);

        // Even if DBs fail to open after a restart (e.g. corrupt/unavailable), persisted
        // savings-history.json keeps the recorded total and per-day history instead of resetting to 0.
        std::fs::write(&store_path, b"not a sqlite database").unwrap();
        let (degraded, ok3) = build_usage_from_paths(
            &projects,
            &usage_jsonl,
            &cache_path,
            &ledger_path,
            Some(&store_path),
            &history_path,
            false,
            None,
            &today,
        );
        assert!(!ok3, "failed DB read must be flagged so usage_now does not cache degraded state");
        assert_eq!(degraded["total"]["saved_est_tokens"], expected_total);
        let degraded_d2 = degraded["days"].as_array().unwrap().iter().find(|d| d["day"] == day2).unwrap();
        assert_eq!(
            degraded_d2["saved_est_tokens"],
            cs_memory::tokens::SIDE_TEST_TOKENS + cs_memory::tokens::LOOKUP_TOKENS
        );
    }
}
