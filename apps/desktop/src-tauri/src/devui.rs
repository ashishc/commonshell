//! Development builds only (`cargo build -p cs-desktop`, no embedded UI):
//! the window loads the UI from the Vite dev server (`build.devUrl`), so UI
//! edits show up live without restarting the app and its sessions. If this
//! checkout's Vite isn't running, the app starts it (its settings, 127.0.0.1
//! only, are in `vite.config.ts`), loads the window once it answers, and
//! stops it on quit. Release builds embed the UI and never get here.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Manager, Url};

/// The Vite this app started; stopped on quit. One started by someone else
/// (`npx tauri dev`, a terminal) is reused and left alone.
static VITE: Mutex<Option<Child>> = Mutex::new(None);

/// `apps/desktop` in the checkout this binary was built from.
fn ui_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    dir.canonicalize().unwrap_or(dir)
}

/// This checkout's Vite answers at `url`. Vite serves `/@fs/` only inside
/// its own project, so one started from another checkout refuses the path.
fn serving(url: &Url) -> bool {
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return false;
    };
    let Some(addr) = (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
    else {
        return false;
    };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let page = ui_dir().join("index.html");
    let request = format!(
        "GET /@fs{} HTTP/1.0\r\nHost: {host}:{port}\r\n\r\n",
        page.display()
    );
    if s.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    let _ = s.take(64 * 1024).read_to_string(&mut reply);
    reply.starts_with("HTTP/1.1 200") && reply.contains("<title>Commonshell</title>")
}

/// Something answers on the dev server's port.
fn listening(url: &Url) -> bool {
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return false;
    };
    (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
}

fn log_path() -> anyhow::Result<PathBuf> {
    Ok(cs_core::config::data_dir()?.join("dev-ui.log"))
}

/// Start this checkout's own Vite (never `npx`, which would download one).
fn start_vite() -> anyhow::Result<Child> {
    let dir = ui_dir();
    let vite = dir.join("node_modules/.bin/vite");
    anyhow::ensure!(
        vite.is_file(),
        "{} is missing; run `npm install` in {}",
        vite.display(),
        dir.display()
    );
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path()?)?;
    Ok(Command::new(vite)
        .current_dir(dir)
        .env("PATH", cs_session::spawn::login_path())
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .spawn()?)
}

/// Make sure this checkout's Vite runs, then (re)load the main window from
/// it. Runs in the background, so the app starts at once.
pub fn start(app: &AppHandle) {
    let Some(url) = app.config().build.dev_url.clone() else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        if serving(&url) {
            return; // the window loaded it itself
        }
        let log = log_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        match start_vite() {
            Ok(child) => *VITE.lock().unwrap_or_else(|e| e.into_inner()) = Some(child),
            Err(e) => return eprintln!("dev UI: could not start Vite: {e:#}"),
        }
        loop {
            std::thread::sleep(Duration::from_millis(250));
            if serving(&url) {
                // The window shows an error page from before; load it again.
                // (By label: wry panics asking a failed page for its URL.)
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.navigate(url);
                }
                return;
            }
            let mut vite = VITE.lock().unwrap_or_else(|e| e.into_inner());
            let Some(child) = vite.as_mut() else { return }; // quitting
            if let Ok(Some(status)) = child.try_wait() {
                vite.take();
                eprintln!("dev UI: Vite stopped ({status}); see {log}");
                // Another checkout's Vite holds the port, and the window has
                // loaded its UI: say so rather than show the wrong code.
                if listening(&url)
                    && let Some(w) = app.get_webview_window("main")
                {
                    let text = format!(
                        "This Commonshell was built from {}, but another checkout's Vite is using {url}. \
                         Stop that Vite and start Commonshell again.",
                        ui_dir().display()
                    );
                    let _ = w.eval(format!(
                        "document.title = 'Commonshell'; document.body.replaceChildren(); \
                         document.body.style.cssText = 'font: 14px -apple-system, sans-serif; padding: 48px'; \
                         document.body.textContent = {};",
                        serde_json::Value::String(text)
                    ));
                }
                return;
            }
        }
    });
}

/// Stop the Vite this app started (on quit), so the port is free again.
pub fn stop() {
    if let Some(mut child) = VITE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}
