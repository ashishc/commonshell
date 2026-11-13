//! Tauri shell: one IPC command that forwards to `pf_core::api::dispatch`
//! (and `pf_sync::api::dispatch` for sync, `pf_team::api::dispatch` for
//! teams on desktop), the same API `pf serve` exposes
//! over HTTP. On desktop, a second command drives agent sessions
//! (`pf_session`), whose output arrives as `session` events.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use pf_core::config::{self, Config};
use pf_core::llm::Router;
use pf_core::store::Store;
use pf_sync::{Node, SharedStore};
use serde_json::Value;
use tauri::Manager;
use tokio::sync::Mutex;

#[cfg(all(desktop, dev))]
mod devui;
#[cfg(desktop)]
mod memory;
#[cfg(desktop)]
mod microbrowser;
#[cfg(desktop)]
mod notify;
#[cfg(mobile)]
mod phone;
#[cfg(desktop)]
mod schedule;
mod sessions;
#[cfg(desktop)]
mod setup;

const AUTO_SYNC_EVERY: Duration = Duration::from_secs(60);

struct AppState {
    store: SharedStore,
    router: Router,
    /// Set once the sync endpoint is up; the UI works without it.
    sync: Arc<OnceLock<Arc<Node>>>,
    /// Teams share learnings over the same endpoint.
    #[cfg(desktop)]
    teams: Option<Arc<pf_team::Teams>>,
}

#[tauri::command]
async fn api(
    state: tauri::State<'_, AppState>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    #[cfg(desktop)]
    if let Some(r) = pf_team::api::dispatch(
        state.teams.as_deref(),
        state.sync.get().map(|n| n.endpoint()),
        &name,
        &args,
    )
    .await
    {
        return r.map_err(|e| format!("{e:#}"));
    }
    let result =
        match pf_sync::api::dispatch(state.sync.get().map(|n| n.as_ref()), &name, &args).await {
            Some(r) => r,
            None => {
                pf_core::api::dispatch(&mut *state.store.lock().await, &state.router, &name, &args)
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
#[cfg(desktop)]
fn team_remote(teams: Option<Arc<pf_team::Teams>>, endpoint: iroh::Endpoint) -> pf_remote::Team {
    Arc::new(move |command: &str, payload: &Value| {
        let (command, teams, endpoint) = (command.to_string(), teams.clone(), endpoint.clone());
        let name = payload["name"].as_str().unwrap_or_default().to_string();
        let args = payload.get("args").cloned().unwrap_or_else(|| serde_json::json!({}));
        Box::pin(async move {
            if !phone_may(&command, &name) {
                anyhow::bail!("`{name}` is not available from a phone");
            }
            if command == "team" {
                return tauri::async_runtime::spawn_blocking(move || pf_library::api::dispatch(&name, &args)).await?;
            }
            pf_team::api::dispatch(teams.as_deref(), Some(&endpoint), &name, &args)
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
    let store = Store::open(&config::data_dir()?.join("pathfinder.db"))?;
    let router = Router::from_config(&Config::load()?.llm)?;
    #[cfg(desktop)]
    let teams = match pf_memory::Config::load()
        .and_then(|m| pf_team::Teams::open(&config::data_dir()?, m.ledger_path()))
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
pub fn run() {
    // Links in chat replies open in the default browser, not in the app window.
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        // Only when a session waits for the person or they asked (`notify`).
        .plugin(tauri_plugin_notification::init());
    platform_plugins(builder)
        .setup(|app| {
            let state = init(app).map_err(|e| format!("Hindwise failed to start: {e:#}"))?;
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
            let feed = pf_remote::LiveFeed::new();
            #[cfg(desktop)]
            {
                app.manage(feed.clone());
                app.manage(microbrowser::Browser::default());
                #[cfg(dev)]
                devui::start(app.handle());
                microbrowser::brief_claude(&manager);
                memory::brief_agent(&manager);
                memory::watch_features(manager.clone());
                memory::spawn_upkeep();
                schedule::spawn(manager.clone());
                if let Err(e) = microbrowser::start(app, feed.clone()) {
                    eprintln!("microbrowser is off: {e:#}");
                }
            }
            #[cfg(desktop)]
            let history = microbrowser::history(app.handle().clone());
            #[cfg(mobile)]
            phone::init(app).map_err(|e| format!("Hindwise failed to start: {e:#}"))?;
            tauri::async_runtime::spawn(async move {
                let started = async {
                    let (dir, cfg) = (config::data_dir()?, Config::load()?.sync);
                    // Web push to paired phone web apps (their notifications while closed).
                    #[cfg(desktop)]
                    let push = pf_remote::Push::open(&dir.join("push"))
                        .map_err(|e| eprintln!("web push is off: {e:#}"))
                        .ok();
                    #[cfg(desktop)]
                    let team_handler = teams.as_ref().map(|t| t.handler());
                    #[cfg(desktop)]
                    let phone_teams = teams.clone();
                    #[cfg(desktop)]
                    let phone_scheduling = schedule::remote(manager.clone());
                    #[cfg(desktop)]
                    let node = Node::start_with(store, &dir, &cfg, move |router, trust| {
                        let endpoint = router.endpoint().clone();
                        let mut server = pf_remote::SessionServer::new(manager, events.clone(), trust.clone())
                            .with_endpoint(endpoint)
                            .with_microbrowser(feed, history)
                            .with_memory(std::sync::Arc::new(memory::remote))
                            .with_team(team_remote(phone_teams.clone(), router.endpoint().clone()))
                            .with_scheduling(phone_scheduling.clone());
                        if let Some(push) = push {
                            push.spawn(trust, events.subscribe());
                            server = server.with_push(push);
                        }
                        let router = router.accept(pf_remote::ALPN_SESSION, server);
                        match team_handler {
                            Some(h) => router.accept(pf_team::ALPN, h),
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
                            pf_library::Library::set_fetcher(move |sha| {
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
        .expect("error while building Hindwise")
        .run(|_app, _event| {
            #[cfg(desktop)]
            match _event {
                tauri::RunEvent::Exit => {
                    microbrowser::shutdown(_app);
                    sessions::shutdown(_app);
                    #[cfg(dev)]
                    devui::stop();
                }
                // Closing the main window keeps Hindwise running for the
                // phone; the floating microbrowser just closes.
                tauri::RunEvent::WindowEvent {
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    label,
                    ..
                } if label != microbrowser::POPOUT => {
                    api.prevent_close();
                    if let Some(w) = _app.get_webview_window(&label) {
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
    tauri::generate_handler![
        api,
        sessions::session,
        memory::team,
        memory::knowledge,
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
        setup::setup_link_pf,
        microbrowser::microbrowser_popout,
        microbrowser::microbrowser_dock,
        microbrowser::microbrowser_replay,
        microbrowser::microbrowser_browse
    ]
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
