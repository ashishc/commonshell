//! Test bridge: serves the built desktop UI to a normal browser, with a shim
//! standing in for Tauri IPC, so end-to-end UI tests can drive real sessions
//! (real `claude` processes) from Chrome. 127.0.0.1 only; not part of the app.
//! Opened with an Android user agent it serves the phone app, answering as
//! the paired Mac would.
//!
//! cargo run -p cs-session --example bridge -- <dist dir> <state dir> [port]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

use cs_session::{Manager, Sink};
use serde_json::{Value, json};

const SHIM: &str = r#"(() => {
  const callbacks = new Map();
  let next = 1;
  const listeners = [];
  // Test hooks, so tests wait for an event instead of pausing: counts on <html>
  // (data-browse-checks, data-update-checks) once a call has answered, and
  // `?checkAfter=<ms>` runs the first update check sooner than the app's 5 s.
  const mark = (key) => { const d = document.documentElement.dataset; d[key] = String(Number(d[key] || 0) + 1); };
  const checkAfter = new URLSearchParams(location.search).get("checkAfter");
  if (checkAfter) window.__csUpdateCheckAfterMs = Number(checkAfter);
  const events = new EventSource("/events");
  const eventsOpen = new Promise((r) => {
    events.addEventListener("open", () => r(), { once: true });
    events.addEventListener("error", () => r(), { once: true });
  });
  window.__TAURI_INTERNALS__ = {
    transformCallback(cb) { const id = next++; callbacks.set(id, cb); return id; },
    unregisterCallback(id) { callbacks.delete(id); },
    async invoke(cmd, args) {
      if (cmd === "plugin:event|listen") {
        listeners.push({ event: args.event, id: args.handler });
        await eventsOpen;
        return args.handler;
      }
      if (cmd === "plugin:event|unlisten") return null;
      if (cmd === "session" || cmd === "api") {
        const res = await fetch(cmd === "api" ? "/api" : "/session", { method: "POST", body: JSON.stringify(args) });
        const body = await res.json();
        if (!body.ok) throw body.error;
        return body.value;
      }
      if (cmd === "microbrowser_browse") {
        try {
          return await window.__TAURI_INTERNALS__.invoke("session", { name: "browse", args: args.args });
        } finally {
          if (args.args?.action === "status") setTimeout(() => mark("browseChecks"));
        }
      }
      if (cmd === "knowledge") return window.__TAURI_INTERNALS__.invoke("session", { name: "knowledge", args: {} });
      if (cmd === "microbrowser_replay") return window.__TAURI_INTERNALS__.invoke("session", { name: "microbrowser_replay", args: {} });
      if (cmd.startsWith("telemetry_")) return window.__TAURI_INTERNALS__.invoke("session", { name: cmd, args });
      // App updates, faked: `?update=0.9.0&notes=...` offers that version. Installing streams
      // download progress; the restart reloads the page without the offer (the new version).
      if (cmd === "plugin:updater|check") {
        setTimeout(() => mark("updateChecks"));
        const q = new URLSearchParams(location.search);
        if (!q.get("update")) return null;
        return { rid: 1, currentVersion: "0.0.0", version: q.get("update"), body: q.get("notes") ?? undefined, rawJson: {} };
      }
      if (cmd === "plugin:updater|download_and_install") {
        const send = (index, message) => callbacks.get(args.onEvent.id)?.({ index, message });
        const total = 4000000, chunk = 1000000;
        send(0, { event: "Started", data: { contentLength: total } });
        for (let i = 1; i <= total / chunk; i++) {
          await new Promise((r) => setTimeout(r, 400));
          send(i, { event: "Progress", data: { chunkLength: chunk } });
        }
        send(total / chunk + 1, { event: "Finished" });
        return null;
      }
      if (cmd === "plugin:process|restart") {
        const q = new URLSearchParams(location.search);
        q.delete("update"); q.delete("notes"); q.set("updated", "1");
        location.search = q.toString();
        return null;
      }
      if (cmd === "plugin:resources|close") return null;
      throw `bridge: unsupported command ${cmd}`;
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
  events.onmessage = (m) => {
    const data = JSON.parse(m.data);
    const [event, payload] = data.__channel ? [data.__channel, data.event] : ["session", data];
    for (const l of listeners) if (l.event === event) callbacks.get(l.id)?.({ event, id: 0, payload });
  };
  // Test hook: what the menu would send (session:new, session:close, ...).
  window.__menu = (id) => { for (const l of listeners) if (l.event === "menu") callbacks.get(l.id)?.({ event: "menu", id: 0, payload: id }); };
})();"#;

type Clients = Arc<Mutex<Vec<Sender<String>>>>;

static PICKED: std::sync::LazyLock<Mutex<String>> =
    std::sync::LazyLock::new(|| Mutex::new("bridge".into()));

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dist = PathBuf::from(
        args.get(1)
            .map(String::as_str)
            .unwrap_or("apps/desktop/dist"),
    );
    let state = PathBuf::from(args.get(2).map(String::as_str).unwrap_or("/tmp/cs-bridge"));
    let port: u16 = args.get(3).and_then(|p| p.parse().ok()).unwrap_or(4871);

    let clients: Clients = Arc::default();
    let fanout = clients.clone();
    let sink: Sink = Arc::new(move |event| {
        let line = serde_json::to_string(&event).unwrap_or_default();
        fanout
            .lock()
            .unwrap()
            .retain(|tx| tx.send(line.clone()).is_ok());
    });
    let manager = Manager::open(state, sink)?;
    // The `cs` built next to this example (target/debug/cs) runs helpers
    // such as Codex's chat bridge, not whichever `cs` is on PATH.
    if let Some(cs) = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.parent()?.join("cs")))
        .filter(|cs| cs.is_file())
    {
        manager.set_cs(cs);
    }

    // Like the desktop app: `cs test` streams live progress to this socket.
    let live_path = cs_core::webtest::live_socket_path()?;
    let _ = std::fs::remove_file(&live_path);
    let live = cs_core::platform::UnixListener::bind(&live_path)?;
    let live_fanout = clients.clone();
    let feed = cs_remote::LiveFeed::new();
    let live_feed = feed.clone();
    thread::spawn(move || {
        for stream in live.incoming().flatten() {
            let (fanout, feed) = (live_fanout.clone(), live_feed.clone());
            thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    let Ok(event) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    // Like the app: `cs test --shared-browser` asks for the browser.
                    if event["type"] == "open_browser" {
                        let _ = browse(&json!({"action": "open", "url": event["url"]}));
                        continue;
                    }
                    let wrapped = json!({"__channel": "microbrowser", "event": event}).to_string();
                    fanout
                        .lock()
                        .unwrap()
                        .retain(|tx| tx.send(wrapped.clone()).is_ok());
                    feed.publish(event);
                }
            });
        }
    });

    // Like the desktop app (src-tauri/src/microbrowser.rs): close a shared browser
    // left by one that was killed in the background so startup never blocks on
    // orphan cleanup (which can be slow on Windows), while `browse("open")` waits
    // on `reap_gate()` before launching a fresh browser.
    let reap_guard = reap_gate().clone().blocking_lock_owned();
    runtime().spawn(async move {
        let _guard = reap_guard;
        cs_core::webtest::browse::reap_stale().await;
    });

    let listener = TcpListener::bind(("127.0.0.1", port))?;
    println!("bridge on http://127.0.0.1:{port}");
    for stream in listener.incoming().flatten() {
        let (m, d, c, f) = (manager.clone(), dist.clone(), clients.clone(), feed.clone());
        thread::spawn(move || {
            let _ = handle(stream, &m, &d, &c, &f);
        });
    }
    Ok(())
}

fn handle(
    mut stream: TcpStream,
    m: &Manager,
    dist: &Path,
    clients: &Clients,
    feed: &cs_remote::LiveFeed,
) -> anyhow::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        reader.read_line(&mut h)?;
        if h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut parts = request.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let path = path.split('?').next().unwrap_or("/");

    match (method, path) {
        ("POST", "/session") => {
            let mut body = vec![0; len];
            reader.read_exact(&mut body)?;
            let req: Value = serde_json::from_slice(&body)?;
            let name = req["name"].as_str().unwrap_or_default().to_string();
            let args = &req["args"];
            let result = match name.as_str() {
                // The phone app's own commands (src-tauri/src/phone.rs).
                // Two paired Macs (both this bridge), to try switching.
                "phone_status" => {
                    let macs = [("bridge", "Bridge Mac"), ("studio", "Studio Mac")]
                        .map(|(id, name)| json!({"id": id, "name": name}));
                    let picked = PICKED.lock().unwrap().clone();
                    let mac = macs.iter().find(|m| m["id"] == picked).cloned();
                    Ok(json!({"paired": true, "mac": mac, "macs": macs, "connected": true}))
                }
                "select_mac" => {
                    *PICKED.lock().unwrap() = args["id"].as_str().unwrap_or("bridge").to_string();
                    Ok(json!({}))
                }
                "link" => {
                    let name = if *PICKED.lock().unwrap() == "studio" {
                        "Studio Mac"
                    } else {
                        "Bridge Mac"
                    };
                    Ok(json!({"state": "connected", "mac": name, "error": null}))
                }
                "connect" => Ok(json!({})),
                "microbrowser_replay" => Ok(json!({ "events": feed.replay() })),
                "test_runs" | "screenshot" => core_api(&name, args),
                "browse" => browse(args),
                // Like the app (src-tauri/src/memory.rs): upkeep if needed, then the summary.
                "knowledge" => (|| {
                    let ledger = cs_memory::Ledger::open(&cs_memory::Config::load()?.ledger_path())?;
                    let _ = cs_memory::maintain::run_if_needed(&ledger);
                    cs_memory::knowledge::summary(&ledger)
                })(),
                // The Mac app's usage counts (src-tauri/src/telemetry.rs), in this bridge's home.
                "telemetry_enabled" => Ok(json!(cs_core::telemetry::enabled())),
                "telemetry_set" => cs_core::telemetry::set_enabled(args["on"] == json!(true)).map(|()| json!(null)),
                "telemetry_panel" => {
                    if let Some(panel) = cs_core::telemetry::panel(args["panel"].as_str().unwrap_or_default()) {
                        cs_core::telemetry::record(cs_core::telemetry::Event::PanelViewed { panel });
                    }
                    Ok(json!(null))
                }
                _ => cs_session::api::dispatch(m, &name, args),
            };
            let reply = match result {
                Ok(v) => json!({"ok": true, "value": v}),
                Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
            };
            respond(
                &mut stream,
                "application/json",
                reply.to_string().as_bytes(),
            )
        }
        ("POST", "/api") => {
            let mut body = vec![0; len];
            reader.read_exact(&mut body)?;
            let req: Value = serde_json::from_slice(&body)?;
            let reply = match core_api(req["name"].as_str().unwrap_or_default(), &req["args"]) {
                Ok(v) => json!({"ok": true, "value": v}),
                Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
            };
            respond(
                &mut stream,
                "application/json",
                reply.to_string().as_bytes(),
            )
        }
        ("GET", "/events") => {
            let (tx, rx): (Sender<String>, Receiver<String>) = channel();
            clients.lock().unwrap().push(tx);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\n\r\n"
            )?;
            stream.flush()?;
            for line in rx {
                write!(stream, "data: {line}\n\n")?;
                stream.flush()?;
            }
            Ok(())
        }
        ("GET", "/__shim.js") => respond(&mut stream, "text/javascript", SHIM.as_bytes()),
        ("GET", p) => {
            let rel = if p == "/" {
                "index.html"
            } else {
                p.trim_start_matches('/')
            };
            if rel.contains("..") {
                return respond_status(&mut stream, "404 Not Found");
            }
            let Ok(mut bytes) = std::fs::read(dist.join(rel)) else {
                return respond_status(&mut stream, "404 Not Found");
            };
            if rel == "index.html" {
                let html = String::from_utf8_lossy(&bytes)
                    .replace("<head>", "<head><script src=\"/__shim.js\"></script>");
                bytes = html.into_bytes();
            }
            let ty = match rel.rsplit('.').next() {
                Some("html") => "text/html",
                Some("js") => "text/javascript",
                Some("css") => "text/css",
                Some("svg") => "image/svg+xml",
                _ => "application/octet-stream",
            };
            respond(&mut stream, ty, &bytes)
        }
        _ => respond_status(&mut stream, "405 Method Not Allowed"),
    }
}

fn respond(stream: &mut TcpStream, ty: &str, body: &[u8]) -> anyhow::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: {ty}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    Ok(())
}

fn respond_status(stream: &mut TcpStream, status: &str) -> anyhow::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    )?;
    Ok(())
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Runtime::new().expect("tokio runtime"))
}

fn reap_gate() -> &'static Arc<tokio::sync::Mutex<()>> {
    static GATE: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
}

/// The hands-on browser, as the desktop app runs it (src-tauri/src/microbrowser.rs).
fn browse(args: &Value) -> anyhow::Result<Value> {
    static SLOT: std::sync::OnceLock<cs_core::webtest::browse::Slot> = std::sync::OnceLock::new();
    let cfg = cs_core::config::Config::load()?.test;
    runtime().block_on(async {
        if args["action"].as_str() == Some("open") {
            let _reaped = reap_gate().lock().await;
        }
        cs_core::webtest::browse::dispatch(SLOT.get_or_init(Default::default), &cfg, args).await
    })
}

/// The desktop app's `api` command (test history, screenshots, tasks).
fn core_api(name: &str, args: &Value) -> anyhow::Result<Value> {
    let mut store =
        cs_core::store::Store::open(&cs_core::config::store_path()?)?;
    let router = cs_core::llm::Router::from_config(&cs_core::config::Config::load()?.llm)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(cs_core::api::dispatch(&mut store, &router, name, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shim_awaits_events_open_before_resolving_listen() {
        assert!(SHIM.contains("eventsOpen"));
        assert!(SHIM.contains("await eventsOpen;"));
    }

    #[test]
    fn reap_gate_is_shared_singleton() {
        assert!(Arc::ptr_eq(reap_gate(), reap_gate()));
    }
}
