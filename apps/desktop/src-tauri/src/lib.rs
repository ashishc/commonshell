//! Tauri shell: one IPC command that forwards to `cs_core::api::dispatch`
//! (and `cs_sync::api::dispatch` for sync, `cs_team::api::dispatch` for
//! teams on desktop), the same API `cs serve` exposes
//! over HTTP. On desktop, a second command drives agent sessions
//! (`cs_session`), whose output arrives as `session` events.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use cs_core::config::{self, Config};
use cs_core::llm::Router;
use cs_core::store::Store;
#[cfg(desktop)]
use cs_core::webtest::local_relay;
use cs_sync::{Node, SharedStore};
use serde_json::Value;
use tauri::Manager;
use tokio::sync::Mutex;

#[cfg(all(desktop, dev))]
mod devui;
#[cfg(desktop)]
mod instance;
#[cfg(desktop)]
mod memory;
#[cfg(desktop)]
mod microbrowser;
#[cfg(desktop)]
mod notify;
#[cfg(mobile)]
mod phone;
#[cfg(desktop)]
mod plugins;
#[cfg(desktop)]
mod schedule;
mod sessions;
#[cfg(desktop)]
mod setup;
#[cfg(desktop)]
mod telemetry;

const AUTO_SYNC_EVERY: Duration = Duration::from_secs(60);

struct AppState {
    store: SharedStore,
    router: Router,
    /// Set once the sync endpoint is up; the UI works without it.
    sync: Arc<OnceLock<Arc<Node>>>,
    /// Teams share learnings over the same endpoint.
    #[cfg(desktop)]
    teams: Option<Arc<cs_team::Teams>>,
}

#[tauri::command]
async fn api(
    state: tauri::State<'_, AppState>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    #[cfg(desktop)]
    if let Some(r) = cs_team::api::dispatch(
        state.teams.as_deref(),
        state.sync.get().map(|n| n.endpoint()),
        &name,
        &args,
    )
    .await
    {
        return r.map_err(|e| format!("{e:#}"));
    }
    // Before the store lock: these run `gs check`, which takes a moment.
    if let Some(r) = cs_core::studio::dispatch(&name, &args).await {
        return r.map_err(|e| format!("{e:#}"));
    }
    let result =
        match cs_sync::api::dispatch(state.sync.get().map(|n| n.as_ref()), &name, &args).await {
            Some(r) => r,
            None => {
                cs_core::api::dispatch(&mut *state.store.lock().await, &state.router, &name, &args)
                    .await
            }
        };
    result.map_err(|e| format!("{e:#}"))
}

/// Library calls a phone may make: reading, searching and syncing the team library.
#[cfg(desktop)]
const PHONE_LIBRARY: &[&str] = &["library_list", "library_search", "library_sync"];

/// Team calls a phone may not make: they take a folder on this Mac (backup,
/// restore), or forget a team's keys.
#[cfg(desktop)]
const PHONE_TEAMS_LOCAL: &[&str] = &["teams_forget", "teams_backup_set", "teams_restore"];

/// Whether a phone may make this team call (`command` is `team` or `teams`).
/// Library add and remove, the cloud settings (they hold keys), and the calls
/// above stay on the desktop.
#[cfg(desktop)]
fn phone_may(command: &str, name: &str) -> bool {
    match command {
        "team" => PHONE_LIBRARY.contains(&name),
        "teams" => name.starts_with("teams_") && !PHONE_TEAMS_LOCAL.contains(&name),
        _ => false,
    }
}

/// The team calls a phone makes, answered from this Mac's teams.
/// The project calls a paired phone may make: list projects (goals) with their
/// tasks, add a project or a task, move a task through its statuses, complete
/// it, plan a project with the agent, and finish, archive or reopen a project.
#[cfg(desktop)]
const PHONE_PROJECTS: &[&str] =
    &["goals", "add_goal", "add_task", "set_status", "update_task", "task_history", "complete_task", "plan_goal", "set_goal_status"];

/// The phone's `projects` calls, answered from the desktop's own goals and tasks
/// through the same API as the desktop's Projects screen.
#[cfg(desktop)]
fn projects_remote(app: tauri::AppHandle) -> cs_remote::Projects {
    Arc::new(move |name: &str, args: &Value| {
        let (app, name, args) = (app.clone(), name.to_string(), args.clone());
        Box::pin(async move {
            // Game Studio's calls only reach game folders in the Studio folder (see `cs_core::studio`).
            if let Some(r) = cs_core::studio::dispatch(&name, &args).await {
                return r;
            }
            if !PHONE_PROJECTS.contains(&name.as_str()) {
                anyhow::bail!("`{name}` is not available from a phone");
            }
            let state = app.state::<AppState>();
            let mut store = state.store.lock().await;
            cs_core::api::dispatch(&mut store, &state.router, &name, &args).await
        })
    })
}

#[cfg(desktop)]
fn team_remote(teams: Option<Arc<cs_team::Teams>>, endpoint: iroh::Endpoint) -> cs_remote::Team {
    Arc::new(move |command: &str, payload: &Value| {
        let (command, teams, endpoint) = (command.to_string(), teams.clone(), endpoint.clone());
        let name = payload["name"].as_str().unwrap_or_default().to_string();
        let args = payload.get("args").cloned().unwrap_or_else(|| serde_json::json!({}));
        Box::pin(async move {
            if !phone_may(&command, &name) {
                anyhow::bail!("`{name}` is not available from a phone");
            }
            if command == "team" {
                return tauri::async_runtime::spawn_blocking(move || cs_library::api::dispatch(&name, &args)).await?;
            }
            cs_team::api::dispatch(teams.as_deref(), Some(&endpoint), &name, &args)
                .await
                .ok_or_else(|| anyhow::anyhow!("`{name}` is not available from a phone"))?
        })
    })
}

fn init(app: &tauri::App) -> anyhow::Result<AppState> {
    // On phones the only writable place is the app's sandbox.
    if cfg!(mobile) {
        config::set_data_dir(app.path().app_data_dir()?)?;
    }
    let store = Store::open(&config::store_path()?)?;
    let router = Router::from_config(&Config::load()?.llm)?;
    #[cfg(desktop)]
    let teams = match cs_memory::Config::load()
        .and_then(|m| cs_team::Teams::open(&config::data_dir()?, m.ledger_path()))
    {
        Ok(t) => Some(Arc::new(t)),
        Err(e) => {
            eprintln!("teams are off: {e:#}");
            None
        }
    };
    Ok(AppState {
        store: Arc::new(Mutex::new(store)),
        router,
        sync: Arc::new(OnceLock::new()),
        #[cfg(desktop)]
        teams,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// The Mac app's bundle id was `dev.pathfinder.app` until 2026-11-16. Bring
/// what macOS keeps per bundle id (the window's place and size, and the
/// release app's web storage: theme, tabs, drafts) to the new id, once.
#[cfg(target_os = "macos")]
fn carry_over_old_bundle_id(new_id: &str) {
    const OLD: &str = "dev.pathfinder.app";
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return };
    let lib = home.join("Library");
    let window = |id: &str| lib.join("Application Support").join(id).join(".window-state.json");
    let (old_window, new_window) = (window(OLD), window(new_id));
    if old_window.is_file() && !new_window.exists() {
        if let Some(dir) = new_window.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::copy(&old_window, &new_window);
    }
    let (old_web, new_web) = (lib.join("WebKit").join(OLD), lib.join("WebKit").join(new_id));
    if old_web.is_dir() && !new_web.exists() {
        let _ = std::process::Command::new("/usr/bin/ditto").arg(&old_web).arg(&new_web).status();
    }
}

pub fn run() {
    #[cfg(target_os = "macos")]
    carry_over_old_bundle_id("com.commonshell.desktop");
    // Links in chat replies open in the default browser, not in the app window.
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        // Only when a session waits for the person or they asked (`notify`).
        .plugin(tauri_plugin_notification::init());
    // Plugin windows load their files from `csplugin://` (see `plugins`).
    #[cfg(desktop)]
    let builder = builder.register_asynchronous_uri_scheme_protocol(plugins::SCHEME, plugins::protocol);
    platform_plugins(builder)
        .setup(|app| {
            // One copy per data folder: a second one hands off and quits before
            // it touches the data folder or the live socket (see `instance`).
            #[cfg(desktop)]
            {
                let dir = config::data_dir().map_err(|e| format!("Commonshell failed to start: {e:#}"))?;
                match instance::claim(&dir) {
                    Ok(Some(lock)) => {
                        Box::leak(Box::new(lock)); // held until the app exits
                        // Nothing else has the store open now: give it its new name.
                        config::rename_old_store(&dir);
                    }
                    Ok(None) => {
                        let background = std::env::args().any(|a| a == sessions::BACKGROUND_ARG);
                        if !background && let Ok(sock) = cs_core::webtest::live_socket_path() {
                            instance::hand_off(&sock);
                        }
                        std::process::exit(0);
                    }
                    Err(e) => eprintln!("couldn't take the app lock: {e}"),
                }
                // Open plugins reload when their installed files change.
                plugins::watch(app.handle().clone());
                // What this app registered under its names from before the
                // rename: the Kiro profile, and the old command's link on the PATH.
                if let Some(agents) = cs_session::kiro::agents_dir()
                    && let Err(e) = cs_session::kiro::migrate_in(&agents)
                {
                    eprintln!("couldn't update the Kiro profile: {e:#}");
                }
                // Commonshell's testing skills, for Claude Code, Kiro and other
                // agents (`cs skills`); never over a copy the person edited.
                std::thread::spawn(|| {
                    let web_tests = cs_memory::Config::load()
                        .map(|c| c.features.on(cs_memory::Feature::WebTests))
                        .unwrap_or(true);
                    if let (true, Ok(home)) = (web_tests, cs_core::bundled_skills::home()) {
                        for e in cs_core::bundled_skills::install_for_agents(&home, false).1 {
                            eprintln!("couldn't install the testing skills: {e:#}");
                        }
                    }
                });
                setup::carry_over_cli_link();
            }
            let state = init(app).map_err(|e| format!("Commonshell failed to start: {e:#}"))?;
            let (store, slot) = (state.store.clone(), state.sync.clone());
            #[cfg(desktop)]
            let teams = state.teams.clone();
            app.manage(state);
            // On desktop, paired phones reach sessions over the sync endpoint.
            #[cfg(desktop)]
            let (manager, events) = sessions::init(app)?;
            #[cfg(desktop)]
            let watcher = (app.handle().clone(), manager.clone());
            #[cfg(desktop)]
            sessions::background(app)?;
            #[cfg(desktop)]
            let feed = cs_remote::LiveFeed::new();
            #[cfg(desktop)]
            let remote_browsers = cs_remote::RemoteBrowsers::new();
            #[cfg(desktop)]
            {
                app.manage(feed.clone());
                app.manage(remote_browsers.clone());
                app.manage(microbrowser::Browser::default());
                #[cfg(dev)]
                devui::start(app.handle());
                microbrowser::brief_claude(&manager);
                memory::brief_agent(&manager);
                memory::watch_features(manager.clone());
                memory::spawn_upkeep();
                telemetry::spawn();
                schedule::spawn(manager.clone());
                // Browser Link's "This computer": agents here reach Chrome through it.
                let relay = local_relay::addr(local_relay::URL).expect("a local URL");
                tauri::async_runtime::spawn(local_relay::keep(relay, Duration::from_secs(5)));
                if let Err(e) = microbrowser::start(app, feed.clone()) {
                    eprintln!("microbrowser is off: {e:#}");
                }
            }
            #[cfg(desktop)]
            let history = microbrowser::history(app.handle().clone());
            #[cfg(desktop)]
            let app_handle = app.handle().clone();
            #[cfg(mobile)]
            phone::init(app).map_err(|e| format!("Commonshell failed to start: {e:#}"))?;
            tauri::async_runtime::spawn(async move {
                let started = async {
                    let (dir, cfg) = (config::data_dir()?, Config::load()?.sync);
                    // Web push to paired phone web apps (their notifications while closed).
                    #[cfg(desktop)]
                    let push = cs_remote::Push::open(&dir.join("push"))
                        .map_err(|e| eprintln!("web push is off: {e:#}"))
                        .ok();
                    #[cfg(desktop)]
                    let team_handler = teams.as_ref().map(|t| t.handler());
                    #[cfg(desktop)]
                    let phone_teams = teams.clone();
                    #[cfg(desktop)]
                    let phone_scheduling = schedule::remote(manager.clone());
                    #[cfg(desktop)]
                    let phone_projects = projects_remote(app_handle.clone());
                    #[cfg(desktop)]
                    let node = Node::start_with(store, &dir, &cfg, move |router, trust| {
                        let endpoint = router.endpoint().clone();
                        // AI agents (Muse) paired to hand this Mac tasks: tasks only,
                        // on their own protocol (see cs_remote::AgentServer).
                        let agents = cs_remote::AgentServer::new(manager.clone(), trust.clone())
                            .map_err(|e| eprintln!("agent tasks are off: {e:#}"))
                            .ok();
                        let mut server = cs_remote::SessionServer::new(manager, events.clone(), trust.clone())
                            .with_endpoint(endpoint)
                            .with_microbrowser(feed, history)
                            .with_memory(std::sync::Arc::new(memory::remote))
                            .with_team(team_remote(phone_teams.clone(), router.endpoint().clone()))
                            .with_scheduling(phone_scheduling.clone())
                            .with_projects(phone_projects.clone())
                            .with_remote_browsers(remote_browsers.clone());
                        if let Some(push) = push {
                            push.spawn(trust, events.subscribe());
                            server = server.with_push(push);
                        }
                        let router = cs_sync::accept_compat(router, cs_remote::ALPN_SESSION, server);
                        let router = match agents {
                            Some(a) => router.accept(cs_remote::ALPN_AGENT, a),
                            None => router,
                        };
                        match team_handler {
                            Some(h) => cs_sync::accept_compat(router, cs_team::ALPN, h),
                            None => router,
                        }
                    })
                    .await;
                    #[cfg(mobile)]
                    let node = Node::start(store, &dir, &cfg).await;
                    node
                };
                match started.await {
                    Ok(node) => {
                        let node = Arc::new(node);
                        // Detached: it stops when the app exits.
                        let _ = node.spawn_auto_sync(AUTO_SYNC_EVERY);
                        #[cfg(desktop)]
                        if let Some(t) = &teams {
                            let _ = t.spawn_auto_sync(node.endpoint().clone(), AUTO_SYNC_EVERY);
                            // Team library files nobody here has cached come from
                            // teammates (library calls run on blocking threads).
                            let (t, n) = (t.clone(), node.clone());
                            cs_library::Library::set_fetcher(move |sha| {
                                tauri::async_runtime::block_on(t.fetch_blob(n.endpoint(), sha))
                            });
                        }
                        #[cfg(desktop)]
                        sessions::watch_phones(watcher.0, watcher.1, node.clone());
                        let _ = slot.set(node);
                    }
                    Err(e) => eprintln!("sync is off: {e:#}"),
                }
            });
            Ok(())
        })
        .invoke_handler(handlers())
        .build(tauri::generate_context!())
        .expect("error while building Commonshell")
        .run(|_app, _event| {
            #[cfg(desktop)]
            match _event {
                tauri::RunEvent::Exit => {
                    microbrowser::shutdown(_app);
                    sessions::shutdown(_app);
                    #[cfg(dev)]
                    devui::stop();
                }
                // Closing the main window keeps Commonshell running for the
                // phone; the floating microbrowser just closes.
                tauri::RunEvent::WindowEvent {
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    label,
                    ..
                } if label != microbrowser::POPOUT && !label.starts_with(plugins::LABEL_PREFIX) => {
                    api.prevent_close();
                    // The window, not get_webview_window: with a plugin panel inside it the
                    // main window holds two webviews, and get_webview_window finds none.
                    if let Some(w) = _app.get_window(&label) {
                        let _ = w.hide();
                    }
                }
                // Clicking the Dock icon brings the window back.
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => sessions::show_main(_app),
                _ => {}
            }
        });
}

#[cfg(desktop)]
fn handlers() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    plugins::guard(tauri::generate_handler![
        api,
        sessions::session,
        memory::team,
        memory::knowledge,
        memory::memory_delete,
        memory::usage,
        memory::memory_settings,
        memory::memory_set,
        memory::agent_features,
        memory::agent_set_feature,
        schedule::schedule_settings,
        schedule::schedule_settings_save,
        schedule::schedule_list,
        schedule::schedule_add,
        schedule::schedule_cancel,
        setup::setup_status,
        setup::setup_install_claude,
        setup::setup_link_cs,
        telemetry::telemetry_panel,
        telemetry::telemetry_enabled,
        telemetry::telemetry_set,
        microbrowser::microbrowser_popout,
        microbrowser::microbrowser_dock,
        microbrowser::microbrowser_replay,
        microbrowser::microbrowser_browse,
        plugins::plugins_list,
        plugins::plugin_install,
        plugins::plugin_remove,
        plugins::plugin_open,
        plugins::plugin_embed,
        plugins::plugin_embed_hide,
        plugins::plugin_embed_close,
        plugins::plugin_theme
    ])
}

#[cfg(mobile)]
fn handlers() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![api, phone::session]
}

/// Phone: scan the Mac's pairing QR code.
#[cfg(mobile)]
fn platform_plugins(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder.plugin(tauri_plugin_barcode_scanner::init())
}

/// Desktop: reopen the window where it was; start in the background at login
/// (only while a phone is paired; see `sessions::watch_phones`).
#[cfg(desktop)]
fn platform_plugins(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![sessions::BACKGROUND_ARG]),
        ))
        // Check for, verify (against tauri.conf.json's key) and install updates; relaunch after.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
}

#[cfg(all(test, desktop))]
mod team_remote_tests {
    use super::phone_may;

    /// What a phone may ask for, and what it may not (the desktop keeps those).
    #[test]
    fn phones_reach_only_the_team_calls_that_need_no_folder_on_the_mac() {
        for (command, name) in [("teams", "teams_list"), ("teams", "teams_invite"), ("team", "library_list"), ("team", "library_sync")] {
            assert!(phone_may(command, name), "{command} {name} should be allowed");
        }
        for (command, name) in [
            ("teams", "teams_forget"),
            ("teams", "teams_backup_set"),
            ("teams", "teams_restore"),
            ("team", "library_add"),
            ("team", "library_remove"),
            ("team", "team_set"),
            ("teams", "library_list"),
            ("other", "teams_list"),
        ] {
            assert!(!phone_may(command, name), "{command} {name} must stay on the desktop");
        }
    }
}
