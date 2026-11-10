//! Tauri shell: one IPC command that forwards to `pf_core::api::dispatch`
//! (and `pf_sync::api::dispatch` for sync), the same API `pf serve` exposes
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
mod sessions;
#[cfg(desktop)]
mod setup;

const AUTO_SYNC_EVERY: Duration = Duration::from_secs(60);

struct AppState {
    store: SharedStore,
    router: Router,
    /// Set once the sync endpoint is up; the UI works without it.
    sync: Arc<OnceLock<Arc<Node>>>,
}

#[tauri::command]
async fn api(
    state: tauri::State<'_, AppState>,
    name: String,
    args: Value,
) -> Result<Value, String> {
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

fn init(app: &tauri::App) -> anyhow::Result<AppState> {
    // On phones the only writable place is the app's sandbox.
    if cfg!(mobile) {
        config::set_data_dir(app.path().app_data_dir()?)?;
    }
    let store = Store::open(&config::data_dir()?.join("pathfinder.db"))?;
    let router = Router::from_config(&Config::load()?.llm)?;
    Ok(AppState {
        store: Arc::new(Mutex::new(store)),
        router,
        sync: Arc::new(OnceLock::new()),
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
            let state = init(app).map_err(|e| format!("Pathfinder failed to start: {e:#}"))?;
            let (store, slot) = (state.store.clone(), state.sync.clone());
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
                if let Err(e) = microbrowser::start(app, feed.clone()) {
                    eprintln!("microbrowser is off: {e:#}");
                }
            }
            #[cfg(desktop)]
            let history = microbrowser::history(app.handle().clone());
            #[cfg(mobile)]
            phone::init(app).map_err(|e| format!("Pathfinder failed to start: {e:#}"))?;
            tauri::async_runtime::spawn(async move {
                let started = async {
                    let (dir, cfg) = (config::data_dir()?, Config::load()?.sync);
                    // Web push to paired phone web apps (their notifications while closed).
                    #[cfg(desktop)]
                    let push = pf_remote::Push::open(&dir.join("push"))
                        .map_err(|e| eprintln!("web push is off: {e:#}"))
                        .ok();
                    #[cfg(desktop)]
                    let node = Node::start_with(store, &dir, &cfg, move |router, trust| {
                        let endpoint = router.endpoint().clone();
                        let mut server = pf_remote::SessionServer::new(manager, events.clone(), trust.clone())
                            .with_endpoint(endpoint)
                            .with_microbrowser(feed, history);
                        if let Some(push) = push {
                            push.spawn(trust, events.subscribe());
                            server = server.with_push(push);
                        }
                        router.accept(pf_remote::ALPN_SESSION, server)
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
        .expect("error while building Pathfinder")
        .run(|_app, _event| {
            #[cfg(desktop)]
            match _event {
                tauri::RunEvent::Exit => {
                    microbrowser::shutdown(_app);
                    sessions::shutdown(_app);
                    #[cfg(dev)]
                    devui::stop();
                }
                // Closing the main window keeps Pathfinder running for the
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
        memory::agent_features,
        memory::agent_set_feature,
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
