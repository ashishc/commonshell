//! The microbrowser: watch web integration tests run, live. `cs test` (run by
//! Claude in a session, or by hand) streams each step and a screenshot per
//! step to this app over a Unix socket in the data directory; the window shows
//! them as a small phone-sized browser, docked or popped out on top, and a
//! paired phone gets them too (`cs_remote::LiveFeed`).

use cs_core::platform::UnixListener;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use anyhow::Result;
use cs_remote::LiveFeed;
use cs_session::Manager;
use serde_json::Value;
use tauri::{AppHandle, Emitter, WebviewUrl, WebviewWindowBuilder};

use crate::notify::Notifier;

pub const POPOUT: &str = "microbrowser";

/// Listen for live test progress and forward it to every window and to
/// `feed`, for phones.
pub fn start(app: &tauri::App, feed: Arc<LiveFeed>) -> Result<()> {
    // A browser left by an app that was killed would run tests where nobody
    // sees them; close it before this app opens its own.
    let slot = tauri::Manager::state::<Browser>(app.handle()).inner().clone();
    tauri::async_runtime::spawn(async move {
        let _held = slot.lock().await;
        cs_core::webtest::browse::reap_stale().await;
    });
    let path = cs_core::webtest::live_socket_path()?;
    let _ = std::fs::remove_file(&path); // a stale socket from a previous run
    let listener = UnixListener::bind(&path)?;
    cs_core::platform::owner_only(&path)?;
    let handle = app.handle().clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (handle, feed) = (handle.clone(), feed.clone());
            thread::spawn(move || {
                let mut reply = stream.try_clone().ok();
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if let Ok(mut event) = serde_json::from_str::<Value>(&line) {
                        // `notify_user` from a session (see `notify`).
                        if event["type"] == "notify" {
                            let result = match tauri::Manager::try_state::<Arc<Notifier>>(&handle) {
                                Some(n) => n.asked(
                                    event["session"].as_str().unwrap_or_default(),
                                    event["title"].as_str(),
                                    event["message"].as_str().unwrap_or_default(),
                                ),
                                None => Err("notifications aren't ready yet".into()),
                            };
                            let answer = match result {
                                Ok(()) => serde_json::json!({"ok": true}),
                                Err(e) => serde_json::json!({"ok": false, "error": e}),
                            };
                            if let Some(w) = reply.as_mut() {
                                let _ = writeln!(w, "{answer}");
                            }
                            continue;
                        }
                        // `cs mcp`'s `remote_browser`: an action in a browser paired over the link.
                        if event["type"] == "remote_browser" {
                            let answer = remote_browser(&handle, &event);
                            if let Some(w) = reply.as_mut() {
                                let _ = writeln!(w, "{answer}");
                            }
                            continue;
                        }
                        // A CSPA worker: its gate hook, or `project_report`.
                        if is_worker_call(&event) {
                            let answer = crate::assistant::from_worker(&handle, &event);
                            if let Some(w) = reply.as_mut() {
                                let _ = writeln!(w, "{answer}");
                            }
                            continue;
                        }
                        // A second copy of the app was opened: show this one instead.
                        if event["type"] == "show" {
                            crate::sessions::show_main(&handle);
                            continue;
                        }
                        // `cs test --shared-browser` with no browser open yet.
                        if event["type"] == "open_browser" {
                            open_for_test(&handle, event["url"].as_str().unwrap_or_default());
                            continue;
                        }
                        // The main window opens its docked view unless the floating one is up.
                        if event["type"] == "run_start" {
                            event["popped"] = tauri::Manager::get_webview_window(&handle, POPOUT).is_some().into();
                        }
                        let _ = handle.emit("microbrowser", &event);
                        feed.publish(event);
                    }
                }
            });
        }
    });
    Ok(())
}

/// Run `{"browser", "action", "args"}` in a browser paired over the link
/// (`cs_remote::RemoteBrowsers`); `list` lists them. Answers `{"ok", "value"|"error"}`.
fn remote_browser(app: &AppHandle, event: &Value) -> Value {
    let Some(browsers) = tauri::Manager::try_state::<Arc<cs_remote::RemoteBrowsers>>(app) else {
        return serde_json::json!({"ok": false, "error": "remote browsers aren't ready yet"});
    };
    let browsers = browsers.inner().clone();
    tauri::async_runtime::block_on(browsers.serve_request(event))
}

/// Open the shared browser on `url` (unless it's open already) and show it.
fn open_for_test(app: &AppHandle, url: &str) {
    let (app, url) = (app.clone(), url.to_string());
    tauri::async_runtime::spawn(async move {
        let slot = tauri::Manager::state::<Browser>(&app).inner().clone();
        let open = slot.lock().await.is_some();
        if !open {
            let _ = browse(&app, &serde_json::json!({"action": "open", "url": url})).await;
        }
        // The floating window shows it already; otherwise dock it in the main window.
        if tauri::Manager::get_webview_window(&app, POPOUT).is_none() {
            let _ = app.emit("microbrowser-dock", ());
            crate::sessions::show_main(&app);
        }
    });
}

/// The `cs` CLI that runs tests, hooks and MCP servers: inside the app
/// bundle (Contents/Resources/bin/cs, which runs this binary in CLI mode; on
/// Linux the .deb's and AppImage's usr/lib/Commonshell/bin/cs), or next
/// to this binary in a development build, otherwise the one on PATH.
pub fn cs_command() -> String {
    #[cfg(windows)]
    if let Some(cs) = windows_cs() {
        return cs;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .and_then(|dir| {
            [dir.join("../Resources/bin/cs"), dir.join("../lib/Commonshell/bin/cs"), dir.join("cs")]
                .into_iter()
                .find(|p| p.is_file())
        })
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_else(|| PathBuf::from("cs"))
        .to_string_lossy()
        .into_owned()
}

/// Windows: `bin\cs.exe` beside the app, a hard link to the app's own program
/// (which runs as the command-line tool under that name; see main.rs). A link
/// rather than a script, because Claude Code starts MCP servers and hooks
/// directly, and Windows won't start a `.cmd` that way. Made again whenever the
/// app's program changed (an update replaces it). Forward slashes, so the path
/// works in Git Bash (Claude Code's shell) as in cmd.
#[cfg(windows)]
fn windows_cs() -> Option<String> {
    use std::sync::OnceLock;
    static CS: OnceLock<Option<String>> = OnceLock::new();
    CS.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        if exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("cs")) {
            return Some(exe.to_string_lossy().replace('\\', "/"));
        }
        let bin = exe.parent()?.join("bin");
        let cs = bin.join("cs.exe");
        let same = |a: &Path, b: &Path| match (a.metadata(), b.metadata()) {
            (Ok(x), Ok(y)) => x.len() == y.len() && x.modified().ok() == y.modified().ok(),
            _ => false,
        };
        if !same(&exe, &cs) {
            let _ = std::fs::create_dir_all(&bin);
            let _ = std::fs::remove_file(&cs); // fails while a cs is running: then the old one stays
            if let Err(e) = std::fs::hard_link(&exe, &cs) {
                eprintln!("couldn't link {}: {e}", cs.display());
            }
        }
        cs.is_file().then(|| cs.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/"))
    })
    .clone()
}

/// For a paired phone: past test runs from this app's store, and the
/// hands-on browser.
pub fn history(app: AppHandle) -> cs_remote::History {
    Arc::new(move |name, args| {
        let app = app.clone();
        Box::pin(async move {
            if name == "browse" {
                return browse(&app, &args).await;
            }
            let state = tauri::Manager::state::<crate::AppState>(&app);
            cs_core::api::dispatch(&mut *state.store.lock().await, &state.router, &name, &args).await
        })
    })
}

/// The browser the user drives by hand, from here or a phone.
pub type Browser = Arc<cs_core::webtest::browse::Slot>;

/// One action in the shared browser. Every view of it (both windows, the
/// phone) refreshes on its own, so what one does shows on the others.
async fn browse(app: &AppHandle, args: &Value) -> Result<Value> {
    let cfg = cs_core::config::Config::load()?.test;
    let slot = tauri::Manager::state::<Browser>(app).inner().clone();
    cs_core::webtest::browse::dispatch(&slot, &cfg, args).await
}

/// Quit Chrome when Commonshell quits.
pub fn shutdown(app: &AppHandle) {
    if let Some(slot) = tauri::Manager::try_state::<Browser>(app) {
        let slot = slot.inner().clone();
        tauri::async_runtime::block_on(async move {
            if let Some(b) = slot.lock().await.take() {
                b.close().await;
            }
        });
    }
}

#[tauri::command]
pub async fn microbrowser_browse(app: AppHandle, args: Value) -> Result<Value, String> {
    browse(&app, &args).await.map_err(|e| format!("{e:#}"))
}

/// Tell Claude, in every session, how to write tests the user can watch
/// (unless web tests are turned off with `cs agent off web_tests`) and how to
/// notify the user when they ask to be told.
pub fn brief_claude(manager: &Manager) {
    let web_tests = cs_memory::Config::load().map(|c| c.features.on(cs_memory::Feature::WebTests)).unwrap_or(true);
    let cs = cs_command();
    let notify = format!(
        "Notifications: only when the user asks to be told about something (\"tell me when it's done\"), run \
`{cs} notify \"<one or two sentences>\"` at that moment; it reaches their Mac and paired phone. Never use it \
otherwise: questions and permission prompts notify them by themselves."
    );
    if !web_tests {
        return manager.set_note(Some(notify));
    }
    manager.set_note(Some(format!(
        "Commonshell testing: web and phone integration tests are Selenium IDE .side files (JSON, \"version\": \"2.0\", \
with \"url\" and \"tests\": [{{\"name\", \"commands\": [{{\"command\", \"target\", \"value\"}}]}}]) under tests/commonshell/ \
in the project, run with `{cs} test --side <file> --no-visual --no-reflect` (--test <name> runs one test; `{cs} runs` lists \
past runs). For any test work, use the Commonshell skills: cs-spec-testing (this workflow), cs-web-testing, \
cs-selenium-testing (every command and locator) and cs-appium-testing (Android and iOS). How to work: first write the manual test cases (numbered steps with the expected result) in a .md file next to \
the .side file, then run each step on its own against the target and check it, and only then add the checked steps to the \
.side file. Never write a whole .side file in one go. \
Where it runs (--target): --target microbrowser runs it in the Commonshell microbrowser, the browser the user watches live and can take over \
(opened on the test's site if it isn't open; if they are already on a page there, it runs from that page); use it for web \
tests unless told otherwise. --target headless (the default) is a fresh headless browser (--headed shows it, --mobile is a phone-sized screen). \
Phones go through Appium (`--target android|ios`; see cs-appium-testing). What the user did by hand in the microbrowser is recorded as a .side file at {recording}; read \
it when they refer to what they just did or ask to turn it into a test. \
Asserts take the element in target and the expected text in value, except assertTitle/verifyTitle (title in target). \
Read the page or the app's element tree first (curl the page; GET <appium>/session/<id>/source) so locators are real, \
not guessed. When a run fails, read the failing step's error, fix the test or the app, and run it again.\n\n{notify}",
        recording = cs_core::webtest::browse::recording_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "~/.commonshell/browser-recording.side".into()),
    )));
}

/// Open (or bring forward) the floating microbrowser window, always on top.
#[tauri::command]
pub fn microbrowser_popout(app: AppHandle) -> Result<(), String> {
    if let Some(w) = tauri::Manager::get_webview_window(&app, POPOUT) {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, POPOUT, WebviewUrl::App("index.html#microbrowser".into()))
        .title("Microbrowser")
        .inner_size(400.0, 800.0)
        .min_inner_size(320.0, 520.0)
        .always_on_top(true)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The current batch so far, for a view that opened mid-run.
#[tauri::command]
pub fn microbrowser_replay(feed: tauri::State<'_, Arc<LiveFeed>>) -> Value {
    serde_json::json!({ "events": feed.replay() })
}

/// Close the floating window and show the microbrowser docked again.
#[tauri::command]
pub fn microbrowser_dock(app: AppHandle) -> Result<(), String> {
    if let Some(w) = tauri::Manager::get_webview_window(&app, POPOUT) {
        let _ = w.destroy();
    }
    let _ = app.emit("microbrowser-dock", ());
    crate::sessions::show_main(&app);
    Ok(())
}

/// A call only a CSPA worker makes, answered by `assistant::from_worker`.
fn is_worker_call(event: &serde_json::Value) -> bool {
    matches!(event["type"].as_str(), Some("gate" | "project_report"))
}

#[cfg(test)]
mod tests {
    use super::is_worker_call;
    use serde_json::json;

    #[test]
    fn only_gate_and_reports_go_to_the_assistant() {
        assert!(is_worker_call(&json!({"type": "gate"})));
        assert!(is_worker_call(&json!({"type": "project_report"})));
        for other in [json!({"type": "approve"}), json!({"type": ["gate"]}), json!({})] {
            assert!(!is_worker_call(&other), "{other}");
        }
    }
}
