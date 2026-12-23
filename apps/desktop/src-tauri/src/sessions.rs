//! Agent sessions for the desktop window: one IPC command forwarding to
//! `cs_session::api::dispatch` (like `api`), with process output pushed as
//! `session` events.

use std::sync::Arc;

use cs_core::config;
use cs_session::{Manager, SessionEvent, Sink};
use serde_json::Value;
use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Wry};
use tokio::sync::broadcast;

use crate::notify::Notifier;

/// Every session event, for the window and for paired phones (`cs_remote`).
pub type Events = broadcast::Sender<SessionEvent>;

pub fn init(app: &tauri::App) -> Result<(Manager, Events), Box<dyn std::error::Error>> {
    // Elsewhere the page handles the shortcuts (Ctrl+Shift+T, …; see the
    // desktop's shortcuts.ts): WebView2 keeps key presses from a native menu,
    // and its Ctrl+letter would take keys from terminals.
    #[cfg(target_os = "macos")]
    app.set_menu(menu(app.handle())?)?;
    app.on_menu_event(|app, event| {
        // Session actions are handled by the window, which knows the active tab.
        if event.id().as_ref().starts_with("session:") {
            let _ = app.emit("menu", event.id().as_ref());
        }
    });
    let handle = app.handle().clone();
    let (events, _) = broadcast::channel::<SessionEvent>(4096);
    let fanout = events.clone();
    let notifier = Notifier::new(handle.clone(), events.clone());
    let watcher = notifier.clone();
    let sink: Sink = Arc::new(move |event| {
        watcher.observe(&event);
        #[cfg(desktop)]
        crate::telemetry::observe(&event);
        let _ = handle.emit("session", &event);
        let _ = fanout.send(event); // no phone connected is fine
    });
    let manager = Manager::open(config::data_dir()?, sink)?;
    // Tasks from AI agents run on this key unless the person chose their login.
    manager.set_agent_key(Arc::new(|| cs_core::secrets::api_key().map(|(k, _)| k.expose().to_string())));
    notifier.attach(manager.clone());
    tauri::Manager::manage(app, notifier);
    // Keep the Mac reachable for paired phones while plugged in (Settings → Phone).
    manager.enable_power();
    apply_saved_theme(app, manager.settings().theme);
    tauri::Manager::manage(app, manager.clone());
    Ok((manager, events))
}

/// Passed by the login item: start without showing the window.
pub const BACKGROUND_ARG: &str = "--background";

/// A menu-bar icon while Commonshell runs, and the window shown at launch
/// unless the login item started it in the background.
pub fn background(app: &tauri::App) -> tauri::Result<()> {
    use tauri::image::Image;
    use tauri::tray::TrayIconBuilder;
    let handle = app.handle();
    let note = MenuItem::with_id(
        handle,
        "tray:note",
        "Running, so your phone can reach your sessions",
        false,
        None::<&str>,
    )?;
    let open = MenuItem::with_id(handle, "tray:open", "Open Commonshell", true, None::<&str>)?;
    let quit = MenuItem::with_id(handle, "tray:quit", "Quit Commonshell", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(handle)?;
    let menu = Menu::with_items(handle, &[&note, &sep, &open, &quit])?;
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .icon_as_template(true)
        .tooltip("Commonshell")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray:open" => show_main(app),
            "tray:quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    if !std::env::args().any(|a| a == BACKGROUND_ARG) {
        show_main(handle);
    }
    Ok(())
}

pub fn show_main(app: &AppHandle) {
    // get_window: a plugin panel makes "main" a window of two webviews (get_webview_window: none).
    if let Some(w) = tauri::Manager::get_window(app, "main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Every few seconds: is a phone paired? Keep-awake and the login item only
/// apply while one is, so a Mac without a phone behaves like any other.
pub fn watch_phones(app: AppHandle, manager: Manager, node: Arc<cs_sync::Node>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let paired = node.paired().await.map(|p| !p.is_empty()).unwrap_or(false);
            manager.set_has_phone(paired);
            sync_login_item(&app, &manager, paired);
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
    });
}

fn sync_login_item(app: &AppHandle, manager: &Manager, has_phone: bool) {
    use tauri_plugin_autostart::ManagerExt;
    let want = manager.settings().open_at_login && has_phone;
    let login = app.autolaunch();
    if login.is_enabled().unwrap_or(!want) != want {
        let _ = if want {
            login.enable()
        } else {
            login.disable()
        };
    }
}

/// Paint the window in the saved theme before the page loads, so a dark
/// preference never flashes light at launch (the page then takes over).
fn apply_saved_theme(app: &tauri::App, theme: cs_session::Theme) {
    use tauri::window::Color;
    let Some(window) = tauri::Manager::get_webview_window(app, "main") else {
        return;
    };
    let (native, canvas) = match theme {
        cs_session::Theme::Light => (
            Some(tauri::Theme::Light),
            Some(Color(0xf4, 0xf5, 0xf4, 0xff)),
        ),
        cs_session::Theme::Dark => (
            Some(tauri::Theme::Dark),
            Some(Color(0x0d, 0x10, 0x0f, 0xff)),
        ),
        cs_session::Theme::System => (None, None),
    };
    let _ = window.set_theme(native);
    if canvas.is_some() {
        let _ = window.set_background_color(canvas);
    }
}

/// The default macOS menu binds Cmd+W to Close Window; here it closes a tab,
/// like Warp. The Edit menu stays so copy and paste work in the web view.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let item =
        |id: &str, label: &str, accel: &str| MenuItem::with_id(app, id, label, true, Some(accel));
    let app_menu = Submenu::with_items(
        app,
        "Commonshell",
        true,
        &[
            &PredefinedMenuItem::about(app, None, Some(AboutMetadata::default()))?,
            &PredefinedMenuItem::separator(app)?,
            &item("session:settings", "Settings…", "CmdOrCtrl+,")?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::quit(app, None)?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let mut tabs: Vec<MenuItem<Wry>> = vec![
        item("session:new", "New Session", "CmdOrCtrl+T")?,
        item("session:shell", "New Shell", "CmdOrCtrl+Alt+T")?,
        item("session:list", "Sessions…", "CmdOrCtrl+O")?,
        item("session:sidebar", "Show or Hide Sidebar", "CmdOrCtrl+B")?,
        item("session:close", "Close Session", "CmdOrCtrl+W")?,
        item("session:next", "Next Session", "CmdOrCtrl+Shift+]")?,
        item("session:prev", "Previous Session", "CmdOrCtrl+Shift+[")?,
    ];
    for n in 1..=9 {
        tabs.push(item(
            &format!("session:goto:{n}"),
            &format!("Session {n}"),
            &format!("CmdOrCtrl+{n}"),
        )?);
    }
    let sep = PredefinedMenuItem::separator(app)?;
    let mut entries: Vec<&dyn tauri::menu::IsMenuItem<Wry>> =
        tabs[..6].iter().map(|i| i as _).collect();
    entries.push(&sep);
    entries.extend(
        tabs[6..]
            .iter()
            .map(|i| i as &dyn tauri::menu::IsMenuItem<Wry>),
    );
    let session = Submenu::with_items(app, "Session", true, &entries)?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::fullscreen(app, None)?,
        ],
    )?;
    Menu::with_items(app, &[&app_menu, &edit, &session, &window])
}

pub fn shutdown(app: &AppHandle) {
    if let Some(m) = tauri::Manager::try_state::<Manager>(app) {
        m.shutdown();
    }
}

#[tauri::command]
pub async fn session(
    manager: tauri::State<'_, Manager>,
    name: String,
    args: Value,
) -> Result<Value, String> {
    let m = manager.inner().clone();
    if name == "create_agent"
        || (name == "create_engine" && args["engine"].as_str() == Some("antigravity"))
    {
        crate::memory::ensure_stack();
    }
    // Starting and stopping processes blocks briefly; keep it off the IPC thread.
    tauri::async_runtime::spawn_blocking(move || cs_session::api::dispatch(&m, &name, &args))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}
