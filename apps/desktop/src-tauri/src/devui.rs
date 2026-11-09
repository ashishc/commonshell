//! Development builds only (`cargo build -p pf-desktop`, no embedded UI):
//! the window loads the UI from the Vite dev server, so UI edits show up live
//! without restarting the app and its sessions. If the server isn't running,
//! start it (localhost only, left running across app restarts) and load the
//! window once it answers. Release builds embed the UI and never get here.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

const ADDR: &str = "127.0.0.1:1420";
/// How long a cold Vite start may take before giving up.
const START: Duration = Duration::from_secs(60);

/// The Vite server for this app answers on `ADDR` (and not something else
/// that happens to use the port).
fn serving() -> bool {
    let Ok(addr) = ADDR.parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let request = format!("GET / HTTP/1.0\r\nHost: {ADDR}\r\n\r\n");
    if s.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut page = String::new();
    let _ = s.take(64 * 1024).read_to_string(&mut page);
    page.contains("<title>Pathfinder</title>") && page.contains("/@vite/client")
}

/// Start Vite in its own process group, so it outlives this app and the
/// next start reuses it. Output goes to `~/.pathfinder/dev-ui.log`.
fn start_vite() -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let log = pf_core::config::data_dir()?.join("dev-ui.log");
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)?;
    Command::new("npx")
        .args([
            "vite",
            "--host",
            "127.0.0.1",
            "--port",
            "1420",
            "--strictPort",
        ])
        .current_dir(dir)
        .env("PATH", pf_session::spawn::login_path())
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .process_group(0)
        .spawn()?;
    Ok(())
}

/// Make sure the dev server runs, then (re)load the windows from it.
pub fn start(app: &AppHandle) {
    if serving() {
        return; // the window loads it itself
    }
    if let Err(e) = start_vite() {
        eprintln!("dev UI: could not start Vite: {e:#}");
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let until = Instant::now() + START;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(250));
            if serving() {
                // The windows show an error page from before; load them again.
                // (Not via `url()`: wry panics on a page that failed to load.)
                for (label, w) in app.webview_windows() {
                    let page = if label == crate::microbrowser::POPOUT {
                        "#microbrowser"
                    } else {
                        ""
                    };
                    if let Ok(url) = format!("http://{ADDR}/{page}").parse() {
                        let _ = w.navigate(url);
                    }
                }
                return;
            }
        }
        eprintln!("dev UI: Vite didn't answer on {ADDR}; see ~/.pathfinder/dev-ui.log");
    });
}
