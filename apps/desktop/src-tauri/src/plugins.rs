//! Plugins (see `cs_core::plugins`): each opens in its own window, labelled
//! `plugin-<id>`, at `csplugin://localhost/<id>/<entry>`. That window can't
//! call Commonshell's commands ([`guard`]) and the scheme serves a window
//! only its own plugin's files and data folder:
//!
//! ```text
//! GET    <id>/<path>              the plugin's own files
//! GET    <id>/__data/<path>       its saved files (Range requests for audio and video)
//! GET    <id>/__data/<dir>/?list  [{name, dir, size, modified}]
//! PUT    <id>/__data/<path>       save a file (folders are made as needed)
//! DELETE <id>/__data/<path>       delete a file or folder
//! POST   <id>/__host/reveal?path= show a saved file in Finder / Explorer
//! GET    <id>/__host/tts/voices   [{id, name, language, gender}] (cs_tts::Voice)
//! GET    <id>/__host/tts/status   {ready, downloading, received, total, error}
//! POST   <id>/__host/tts/prepare  start the voice model's download (202)
//! POST   <id>/__host/tts          {"text", "voice"?, "speed"?} -> audio/wav
//! POST   <id>/__host/screen/start?path=  record the screen into that file (macOS: the system's
//!                                  own capture toolbar; 403 {"error":"permission"} until the
//!                                  person allows Screen Recording; 501 elsewhere)
//! GET    <id>/__host/screen/status {state: idle|recording|done|cancelled|failed, path?, size?, error?}
//! POST   <id>/__host/screen/stop   stop the recording (it is saved)
//! POST   <id>/__host/screen/cancel stop it and throw it away
//! ```
//!
//! The text-to-speech routes are desktop only (Kokoro, see `cs_tts`).
//!
//! Nothing listens on the network: the scheme exists only inside the app.
//!
//! Hot reload ([`watch`]): an open plugin reloads when its installed files change.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use cs_core::plugins;
use serde_json::json;
use tauri::http::{header, Request, Response, StatusCode};
use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::{AppHandle, Manager, UriSchemeContext, WebviewUrl, WebviewWindowBuilder};

pub const SCHEME: &str = "csplugin";
pub const LABEL_PREFIX: &str = "plugin-";

/// Plugin pages may load only their own files: no network, no other scheme.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' blob: data:; media-src 'self' blob: data: mediastream:; \
    connect-src 'self' blob: data:; worker-src 'self' blob:; font-src 'self' data:; \
    object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'";

/// Largest Range response, so a long video streams instead of loading at once.
const MAX_CHUNK: u64 = 4 << 20;

fn origin() -> &'static str {
    if cfg!(windows) { "http://csplugin.localhost" } else { "csplugin://localhost" }
}

/// Commands from a plugin window are refused before they reach a handler.
pub fn guard<F>(inner: F) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static
where
    F: Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static,
{
    move |invoke| {
        if invoke.message.webview_ref().label().starts_with(LABEL_PREFIX) {
            invoke.resolver.reject("plugins can't use Commonshell's commands");
            return true;
        }
        inner(invoke)
    }
}

fn text(status: StatusCode, body: impl Into<String>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(body.into().into_bytes())
        .unwrap()
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("m4a") => "audio/mp4",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg" | "opus") => "audio/ogg",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| percent_decode(&v.replace('+', " "))).flatten()
    })
}

/// Serve a file, honouring a single `Range: bytes=a-b`.
fn file_response(path: &Path, range: Option<&str>, html: bool) -> Response<Vec<u8>> {
    let Ok(mut f) = std::fs::File::open(path) else { return text(StatusCode::NOT_FOUND, "not found") };
    let Ok(meta) = f.metadata() else { return text(StatusCode::NOT_FOUND, "not found") };
    if !meta.is_file() {
        return text(StatusCode::NOT_FOUND, "not found");
    }
    let size = meta.len();
    let mut b = Response::builder()
        .header(header::CONTENT_TYPE, mime(path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");
    if html {
        b = b.header("Content-Security-Policy", CSP);
    }
    let parsed = range.and_then(|r| r.strip_prefix("bytes=")).and_then(|r| {
        let (a, z) = r.split(',').next()?.split_once('-')?;
        match (a.trim(), z.trim()) {
            ("", z) => {
                let n: u64 = z.parse().ok()?;
                Some((size.saturating_sub(n), size.saturating_sub(1)))
            }
            (a, "") => Some((a.parse().ok()?, size.saturating_sub(1))),
            (a, z) => Some((a.parse().ok()?, z.parse::<u64>().ok()?.min(size.saturating_sub(1)))),
        }
    });
    if let Some((start, end)) = parsed {
        if start >= size || start > end {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(Vec::new())
                .unwrap();
        }
        let end = end.min(start + MAX_CHUNK - 1);
        let mut buf = vec![0; (end - start + 1) as usize];
        if f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut buf)).is_err() {
            return text(StatusCode::INTERNAL_SERVER_ERROR, "couldn't read the file");
        }
        return b
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))
            .body(buf)
            .unwrap();
    }
    let mut buf = Vec::with_capacity(size as usize);
    if f.read_to_end(&mut buf).is_err() {
        return text(StatusCode::INTERNAL_SERVER_ERROR, "couldn't read the file");
    }
    b.status(StatusCode::OK).body(buf).unwrap()
}

fn list_dir(dir: &Path) -> Response<Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return text(StatusCode::NOT_FOUND, "[]") };
    let items: Vec<_> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let modified = m.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
            Some(json!({ "name": e.file_name().to_string_lossy(), "dir": m.is_dir(), "size": m.len(), "modified": modified }))
        })
        .collect();
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(serde_json::to_vec(&items).unwrap())
        .unwrap()
}

/// Write via a temporary file beside the target, so a reader never sees half a file.
fn write_file(path: &Path, body: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_file_name(format!(".{}.part", path.file_name().unwrap().to_string_lossy()));
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

fn data_dir_for(id: &str) -> Result<PathBuf, String> {
    let d = plugins::plugin_data_dir(id).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

/// Answer one `csplugin://` request from the webview labelled `label`.
pub fn handle(label: &str, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = req.uri().path().trim_start_matches('/');
    let Some((id, rest)) = path.split_once('/') else { return text(StatusCode::NOT_FOUND, "not found") };
    // A window may only use its own plugin (not another plugin's, and not
    // pages elsewhere in the app such as the microbrowser).
    if label != format!("{LABEL_PREFIX}{id}") || !plugins::valid_id(id) {
        return text(StatusCode::FORBIDDEN, "not this window's plugin");
    }
    let Some(rest) = percent_decode(rest) else { return text(StatusCode::BAD_REQUEST, "bad path") };
    let query = req.uri().query().unwrap_or("");
    let range = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
    let method = req.method().as_str();

    if let Some(rel) = rest.strip_prefix("__data/").or((rest == "__data").then_some("")) {
        let base = match data_dir_for(id) {
            Ok(b) => b,
            Err(e) => return text(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        let rel = rel.trim_end_matches('/');
        let Some(target) = plugins::resolve_inside(&base, rel) else {
            return text(StatusCode::FORBIDDEN, "outside the plugin's folder");
        };
        return match method {
            "GET" | "HEAD" if query == "list" => list_dir(&target),
            "GET" | "HEAD" => file_response(&target, range, false),
            "PUT" if !rel.is_empty() => match write_file(&target, req.body()) {
                Ok(()) => Response::builder().status(StatusCode::NO_CONTENT).body(Vec::new()).unwrap(),
                Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            },
            "DELETE" if !rel.is_empty() => {
                let r = if target.is_dir() { std::fs::remove_dir_all(&target) } else { std::fs::remove_file(&target) };
                match r {
                    Ok(()) => Response::builder().status(StatusCode::NO_CONTENT).body(Vec::new()).unwrap(),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => text(StatusCode::NOT_FOUND, "not found"),
                    Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
                }
            }
            _ => text(StatusCode::METHOD_NOT_ALLOWED, "not allowed"),
        };
    }

    if rest == "__host/reveal" && method == "POST" {
        let base = match data_dir_for(id) {
            Ok(b) => b,
            Err(e) => return text(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        let rel = query_param(query, "path").unwrap_or_default();
        return match plugins::resolve_inside(&base, &rel).filter(|p| p.exists()) {
            Some(p) => match tauri_plugin_opener::reveal_item_in_dir(&p) {
                Ok(()) => Response::builder().status(StatusCode::NO_CONTENT).body(Vec::new()).unwrap(),
                Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            },
            None => text(StatusCode::NOT_FOUND, "no such file"),
        };
    }

    if let Some(route) = rest.strip_prefix("__host/tts/").or((rest == "__host/tts").then_some("")) {
        return tts(method, route, req.body());
    }

    if let Some(route) = rest.strip_prefix("__host/screen/") {
        let base = match data_dir_for(id) {
            Ok(b) => b,
            Err(e) => return text(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        return screen::route(id, &base, method, route, query);
    }

    if method != "GET" && method != "HEAD" {
        return text(StatusCode::METHOD_NOT_ALLOWED, "not allowed");
    }
    let (dir, manifest) = match plugins::get(id) {
        Ok(x) => x,
        Err(e) => return text(StatusCode::NOT_FOUND, format!("{e:#}")),
    };
    let rel = if rest.is_empty() { manifest.entry.as_str() } else { rest.as_str() };
    match plugins::resolve_inside(&dir, rel) {
        Some(p) => {
            let html = matches!(p.extension().and_then(|e| e.to_str()), Some("html" | "htm"));
            file_response(&p, range, html)
        }
        None => text(StatusCode::FORBIDDEN, "outside the plugin"),
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
/// Screen recording for plugins. On macOS it runs the system's `screencapture` with its
/// capture toolbar, so the person picks a screen, window or area and stops it from the menu
/// bar, the same as ⌘⇧5; the file goes straight into the plugin's own folder.
mod screen {
    use super::*;
    use std::process::{Child, Command};
    use std::sync::Mutex;

    struct Rec {
        plugin: String,
        child: Child,
        file: PathBuf,
        rel: String,
        cancelled: bool,
    }
    static REC: Mutex<Option<Rec>> = Mutex::new(None);

    #[cfg(target_os = "macos")]
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    pub fn route(id: &str, base: &Path, method: &str, route: &str, query: &str) -> Response<Vec<u8>> {
        match (route, method) {
            ("start", "POST") => start(id, base, query),
            ("status", "GET") => status(id),
            ("stop", "POST") => signal(id, false),
            ("cancel", "POST") => signal(id, true),
            _ => text(StatusCode::NOT_FOUND, "not found"),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn start(_: &str, _: &Path, _: &str) -> Response<Vec<u8>> {
        // Windows and Linux webviews have their own screen picker (getDisplayMedia).
        text(StatusCode::NOT_IMPLEMENTED, "use the webview's screen capture")
    }

    #[cfg(target_os = "macos")]
    fn start(id: &str, base: &Path, query: &str) -> Response<Vec<u8>> {
        let rel = query_param(query, "path").unwrap_or_default();
        if !rel.ends_with(".mov") {
            return text(StatusCode::BAD_REQUEST, "path must end in .mov");
        }
        let Some(file) = plugins::resolve_inside(base, &rel) else {
            return text(StatusCode::FORBIDDEN, "outside the plugin's folder");
        };
        // SAFETY: plain CoreGraphics calls with no arguments.
        if !unsafe { CGPreflightScreenCaptureAccess() } {
            // Shows the system's question once, and lists Commonshell in System Settings.
            unsafe { CGRequestScreenCaptureAccess() };
            return json_response(StatusCode::FORBIDDEN, &json!({ "error": "permission" }));
        }
        let mut cur = REC.lock().unwrap();
        if let Some(r) = cur.as_mut()
            && matches!(r.child.try_wait(), Ok(None))
        {
            return text(StatusCode::CONFLICT, "already recording");
        }
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::remove_file(&file);
        // -i -U -J video: the capture toolbar, starting on video; -k shows clicks; -x no sounds.
        match Command::new("/usr/sbin/screencapture").args(["-i", "-U", "-J", "video", "-k", "-x"]).arg(&file).spawn() {
            Ok(child) => {
                *cur = Some(Rec { plugin: id.to_string(), child, file, rel, cancelled: false });
                Response::builder().status(StatusCode::ACCEPTED).body(Vec::new()).unwrap()
            }
            Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, format!("couldn't start screencapture: {e}")),
        }
    }

    fn status(id: &str) -> Response<Vec<u8>> {
        let mut cur = REC.lock().unwrap();
        let Some(r) = cur.as_mut().filter(|r| r.plugin == id) else {
            return json_response(StatusCode::OK, &json!({ "state": "idle" }));
        };
        let v = match r.child.try_wait() {
            Ok(None) => json!({ "state": "recording" }),
            Ok(Some(code)) => {
                let size = std::fs::metadata(&r.file).map(|m| m.len()).unwrap_or(0);
                if r.cancelled {
                    let _ = std::fs::remove_file(&r.file);
                    json!({ "state": "cancelled" })
                } else if size > 0 {
                    json!({ "state": "done", "path": r.rel, "size": size })
                } else if code.success() {
                    json!({ "state": "cancelled" }) // Esc in the toolbar: nothing recorded
                } else {
                    json!({ "state": "failed", "error": format!("screencapture ended with {code}") })
                }
            }
            Err(e) => json!({ "state": "failed", "error": e.to_string() }),
        };
        if v["state"] != "recording" {
            *cur = None;
        }
        json_response(StatusCode::OK, &v)
    }

    /// Stop: SIGINT, which screencapture treats like the menu bar's stop button (the file is
    /// written). Cancel: the same, and the file is thrown away.
    fn signal(id: &str, cancel: bool) -> Response<Vec<u8>> {
        let mut cur = REC.lock().unwrap();
        let Some(r) = cur.as_mut().filter(|r| r.plugin == id) else {
            return text(StatusCode::NOT_FOUND, "not recording");
        };
        r.cancelled |= cancel;
        if matches!(r.child.try_wait(), Ok(None)) {
            let _ = Command::new("/bin/kill").args(["-INT", &r.child.id().to_string()]).status();
        }
        Response::builder().status(StatusCode::ACCEPTED).body(Vec::new()).unwrap()
    }
}

/// Longest text one `POST __host/tts` may speak.
const MAX_TTS_CHARS: usize = 5000;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
#[derive(serde::Deserialize)]
struct SpeakRequest {
    text: String,
    voice: Option<String>,
    speed: Option<f32>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn json_response(status: StatusCode, v: &impl serde::Serialize) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(serde_json::to_vec(v).unwrap())
        .unwrap()
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn tts(method: &str, route: &str, body: &[u8]) -> Response<Vec<u8>> {
    match (route, method) {
        ("voices", "GET" | "HEAD") => json_response(StatusCode::OK, &cs_tts::voices()),
        ("status", "GET" | "HEAD") => json_response(StatusCode::OK, &cs_tts::status()),
        ("prepare", "POST") => {
            cs_tts::prepare();
            Response::builder().status(StatusCode::ACCEPTED).body(Vec::new()).unwrap()
        }
        ("", "POST") => speak(body, || cs_tts::status().ready),
        ("voices" | "status" | "prepare" | "", _) => text(StatusCode::METHOD_NOT_ALLOWED, "not allowed"),
        _ => text(StatusCode::NOT_FOUND, "not found"),
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
fn tts(_method: &str, _route: &str, _body: &[u8]) -> Response<Vec<u8>> {
    text(StatusCode::NOT_FOUND, "text to speech isn't available on this device")
}

/// `POST __host/tts`: check the request, then speak it (blocking; the scheme
/// handler already runs on its own thread).
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn speak(body: &[u8], ready: impl Fn() -> bool) -> Response<Vec<u8>> {
    let r: SpeakRequest = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(e) => return text(StatusCode::BAD_REQUEST, format!("expected {{\"text\", \"voice\", \"speed\"}}: {e}")),
    };
    if r.text.trim().is_empty() {
        return text(StatusCode::BAD_REQUEST, "there's no text to speak");
    }
    if r.text.chars().count() > MAX_TTS_CHARS {
        return text(StatusCode::BAD_REQUEST, format!("the text is longer than {MAX_TTS_CHARS} characters"));
    }
    let voice = r.voice.filter(|v| !v.is_empty()).unwrap_or_else(|| cs_tts::DEFAULT_VOICE.to_string());
    if !cs_tts::voices().iter().any(|v| v.id == voice) {
        return text(StatusCode::BAD_REQUEST, format!("no voice called {voice:?}"));
    }
    if !ready() {
        return text(StatusCode::CONFLICT, cs_tts::NOT_READY);
    }
    match cs_tts::speak(&r.text, &voice, r.speed.unwrap_or(1.0)) {
        Ok(pcm) => Response::builder()
            .header(header::CONTENT_TYPE, "audio/wav")
            .header(header::CACHE_CONTROL, "no-store")
            .body(cs_tts::wav_bytes(&pcm, cs_tts::SAMPLE_RATE))
            .unwrap(),
        Err(e) if e.to_string() == cs_tts::NOT_READY => text(StatusCode::CONFLICT, cs_tts::NOT_READY),
        Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

/// The scheme handler for `Builder::register_asynchronous_uri_scheme_protocol`.
pub fn protocol(ctx: UriSchemeContext<'_, tauri::Wry>, req: Request<Vec<u8>>, responder: tauri::UriSchemeResponder) {
    let label = ctx.webview_label().to_string();
    // File work off the webview's thread.
    std::thread::spawn(move || responder.respond(handle(&label, &req)));
}

#[tauri::command]
pub fn plugins_list() -> Result<Vec<plugins::PluginInfo>, String> {
    plugins::list().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn plugin_install(app: AppHandle, source: String) -> Result<plugins::Manifest, String> {
    let m = plugins::install(&source).map_err(|e| format!("{e:#}"))?;
    // A window still open on the old files reloads them.
    if let Some(w) = app.get_webview_window(&format!("{LABEL_PREFIX}{}", m.id)) {
        let _ = w.eval("location.reload()");
    }
    Ok(m)
}

#[tauri::command]
pub fn plugin_remove(app: AppHandle, id: String, purge: bool) -> Result<(), String> {
    close_all(&app, &format!("{LABEL_PREFIX}{id}"));
    plugins::remove(&id, purge).map_err(|e| format!("{e:#}"))
}

/// Closes a plugin's own window and its panel in the main window, whichever are open.
fn close_all(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.destroy();
    } else if let Some(v) = app.get_webview(label) {
        let _ = v.close();
    }
}

/// What a plugin's webview loads, and the pages it may stay on.
fn start_url(id: &str, theme: Option<&str>) -> Result<(plugins::Manifest, String, String, tauri::Url), String> {
    let (_, m) = plugins::get(id).map_err(|e| format!("{e:#}"))?;
    let label = format!("{LABEL_PREFIX}{}", m.id);
    let theme = match theme {
        Some("dark") => "dark",
        Some("light") => "light",
        _ => "",
    };
    let home = format!("{}/{}/", origin(), m.id);
    let url: tauri::Url = format!("{home}{}?theme={theme}", m.entry).parse().map_err(|e| format!("{e}"))?;
    Ok((m, label, home, url))
}

// The microphone (for recording narration) and screen capture (recording a screen or window,
// chosen in the system's own picker); no camera, no anything else. macOS still asks the
// person once (NSMicrophoneUsageDescription, Screen Recording).
fn permission(kind: &PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::Microphone | PermissionKind::DisplayCapture => PermissionResponse::Allow,
        _ => PermissionResponse::Deny,
    }
}

// Stays on the plugin's own pages; links elsewhere open in the browser.
fn navigation(home: String) -> impl Fn(&tauri::Url) -> bool + Send + 'static {
    move |u| {
        let ok = u.as_str().starts_with(&home);
        if !ok && matches!(u.scheme(), "http" | "https") {
            let _ = tauri_plugin_opener::open_url(u.as_str(), None::<&str>);
        }
        ok
    }
}

/// Open (or bring forward) a plugin's own window. If it is open as a panel in the main
/// window, that panel closes: a plugin is open in one place at a time.
#[tauri::command]
pub fn plugin_open(app: AppHandle, id: String, theme: Option<String>) -> Result<(), String> {
    let (m, label, home, url) = start_url(&id, theme.as_deref())?;
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    if let Some(v) = app.get_webview(&label) {
        let _ = v.close();
    }
    let size = m.window.clone().unwrap_or(plugins::WindowSize { width: 1100.0, height: 760.0, min_width: None, min_height: None });
    let mut b = WebviewWindowBuilder::new(&app, &label, WebviewUrl::CustomProtocol(url))
        .title(&m.name)
        .inner_size(size.width, size.height)
        .on_permission_request(|_, kind| permission(&kind))
        .on_navigation(navigation(home));
    if let (Some(w), Some(h)) = (size.min_width, size.min_height) {
        b = b.min_inner_size(w, h);
    }
    b.build().map(|_| ()).map_err(|e| e.to_string())
}

/// Tell every open plugin (windows and panels) that Commonshell's theme changed, so it
/// follows the app live. Only "light" or "dark" is passed on.
#[tauri::command]
pub fn plugin_theme(app: AppHandle, theme: String) {
    let t = if theme == "dark" { "dark" } else { "light" };
    for (label, v) in app.webviews() {
        if label.starts_with(LABEL_PREFIX) {
            let _ = v.eval(format!("window.__csSetTheme && window.__csSetTheme('{t}')"));
        }
    }
}

/// Hot reload: when an installed plugin's files change (`cs plugin install`,
/// `cs plugin dev <folder>`, or an edit in place), its open window or panel reloads,
/// with no app restart. Before reloading, it awaits the plugin's own
/// `window.__csBeforeReload()` if there is one (to save its work); if that returns
/// false (say, a recording is running), the reload is skipped.
pub fn watch(app: AppHandle) {
    use std::collections::HashMap;
    std::thread::spawn(move || {
        let mut seen: HashMap<String, u64> = HashMap::new();
        // A change is acted on once it holds for one more look, so a half-copied install waits.
        let mut settling: HashMap<String, u64> = HashMap::new();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(600));
            let Ok(root) = plugins::plugins_dir() else { continue };
            let Ok(dir) = std::fs::read_dir(&root) else { continue };
            for e in dir.flatten() {
                let id = e.file_name().to_string_lossy().into_owned();
                if !plugins::valid_id(&id) {
                    continue; // also skips the install's .<id>.installing / .old folders
                }
                let Some(fp) = plugins::fingerprint(&e.path()) else { continue };
                match seen.get(&id) {
                    None => {
                        seen.insert(id, fp);
                    }
                    Some(old) if *old == fp => {
                        settling.remove(&id);
                    }
                    Some(_) if settling.get(&id) == Some(&fp) => {
                        settling.remove(&id);
                        seen.insert(id.clone(), fp);
                        reload(&app, &id);
                    }
                    Some(_) => {
                        settling.insert(id, fp);
                    }
                }
            }
        }
    });
}

/// Reload plugin `id` wherever it is open (see [`watch`]).
fn reload(app: &AppHandle, id: &str) {
    let label = format!("{LABEL_PREFIX}{id}");
    for (l, v) in app.webviews() {
        if l == label {
            let _ = v.eval(
                "(async () => { let go = true; try { if (window.__csBeforeReload) go = (await window.__csBeforeReload()) !== false; } catch {} if (go) location.reload(); })()",
            );
        }
    }
}

/// Where a plugin's panel sits in the main window, in CSS pixels from the window's top left.
#[derive(serde::Deserialize, Clone, Copy)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Show a plugin as a panel inside the main window, at `bounds`. It is the same isolated
/// webview as its own window (label `plugin-<id>`: no app commands, only its own data).
/// Returns "window" without doing anything when the plugin is open in its own window,
/// unless `take` is set, which closes that window and brings the plugin here.
#[tauri::command]
pub fn plugin_embed(app: AppHandle, id: String, theme: Option<String>, bounds: Bounds, take: Option<bool>) -> Result<String, String> {
    let (_, label, home, url) = start_url(&id, theme.as_deref())?;
    if let Some(w) = app.get_webview_window(&label) {
        if !take.unwrap_or(false) {
            return Ok("window".into());
        }
        let _ = w.destroy();
    }
    let pos = tauri::LogicalPosition::new(bounds.x.max(0.0), bounds.y.max(0.0));
    let size = tauri::LogicalSize::new(bounds.width.max(1.0), bounds.height.max(1.0));
    if let Some(v) = app.get_webview(&label) {
        let _ = v.set_position(pos);
        let _ = v.set_size(size);
        let _ = v.show();
        // A panel kept from earlier may have loaded under the other theme.
        if let Some(t @ ("dark" | "light")) = theme.as_deref() {
            let _ = v.eval(format!("window.__csSetTheme && window.__csSetTheme('{t}')"));
        }
        return Ok("panel".into());
    }
    let main = app.get_window("main").ok_or("the main window isn't open")?;
    let b = tauri::webview::WebviewBuilder::new(&label, WebviewUrl::CustomProtocol(url))
        .on_permission_request(|_, kind| permission(&kind))
        .on_navigation(navigation(home));
    main.add_child(b, pos, size).map_err(|e| e.to_string())?;
    Ok("panel".into())
}

/// Hide a plugin's panel (switching to a session, or a menu opening over it). It keeps
/// running, so a recording in progress carries on.
#[tauri::command]
pub fn plugin_embed_hide(app: AppHandle, id: String) {
    if app.get_webview_window(&format!("{LABEL_PREFIX}{id}")).is_none()
        && let Some(v) = app.get_webview(&format!("{LABEL_PREFIX}{id}"))
    {
        let _ = v.hide();
    }
}

/// Close a plugin's panel in the main window.
#[tauri::command]
pub fn plugin_embed_close(app: AppHandle, id: String) {
    let label = format!("{LABEL_PREFIX}{id}");
    if app.get_webview_window(&label).is_none()
        && let Some(v) = app.get_webview(&label)
    {
        let _ = v.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(method: &str, uri: &str, body: &[u8]) -> Request<Vec<u8>> {
        Request::builder().method(method).uri(uri).body(body.to_vec()).unwrap()
    }

    #[test]
    fn only_the_plugins_own_window() {
        let r = handle("main", &req("GET", "csplugin://localhost/commonshell-video-editor/index.html", b""));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = handle("plugin-other", &req("GET", "csplugin://localhost/commonshell-video-editor/__data/x", b""));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = handle("microbrowser", &req("POST", "csplugin://localhost/commonshell-video-editor/__host/reveal?path=x", b""));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn data_round_trip_range_list_and_escape() {
        let t = tempfile::tempdir().unwrap();
        // The only test in this crate that touches the data folder.
        unsafe { std::env::set_var("COMMONSHELL_HOME", t.path()) };
        let l = "plugin-test-plugin";
        let base = "csplugin://localhost/test-plugin/__data";
        let r = handle(l, &req("PUT", &format!("{base}/projects/a%20b/clip.bin"), b"0123456789"));
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        let r = handle(l, &req("GET", &format!("{base}/projects/a%20b/clip.bin"), b""));
        assert_eq!(r.body(), b"0123456789");
        let mut g = req("GET", &format!("{base}/projects/a%20b/clip.bin"), b"");
        g.headers_mut().insert(header::RANGE, "bytes=2-4".parse().unwrap());
        let r = handle(l, &g);
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.body(), b"234");
        assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes 2-4/10");
        let r = handle(l, &req("GET", &format!("{base}/projects/?list"), b""));
        let v: serde_json::Value = serde_json::from_slice(r.body()).unwrap();
        assert_eq!(v[0]["name"], "a b");
        assert_eq!(v[0]["dir"], true);
        for bad in ["/..%2F..%2Fsecret", "/../x", "/%2e%2e/x"] {
            let r = handle(l, &req("PUT", &format!("{base}{bad}"), b"x"));
            assert!(r.status() == StatusCode::FORBIDDEN || r.status() == StatusCode::BAD_REQUEST, "{bad}: {}", r.status());
        }
        let r = handle(l, &req("DELETE", &format!("{base}/projects/a%20b"), b""));
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        let r = handle(l, &req("GET", &format!("{base}/nothing.json"), b""));
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    // The routes that need neither the data folder nor the model.
    #[test]
    fn tts_voices_and_routing() {
        let l = "plugin-commonshell-video-editor";
        let base = "csplugin://localhost/commonshell-video-editor/__host/tts";
        let r = handle(l, &req("GET", &format!("{base}/voices"), b""));
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "application/json");
        let v: serde_json::Value = serde_json::from_slice(r.body()).unwrap();
        let voices = v.as_array().unwrap();
        assert!(voices.iter().any(|x| x["id"] == cs_tts::DEFAULT_VOICE));
        assert!(voices.iter().all(|x| x["language"].as_str().unwrap().starts_with("en-")));
        for (m, path, want) in [
            ("POST", "/voices", StatusCode::METHOD_NOT_ALLOWED),
            ("GET", "/prepare", StatusCode::METHOD_NOT_ALLOWED),
            ("GET", "", StatusCode::METHOD_NOT_ALLOWED),
            ("GET", "/nope", StatusCode::NOT_FOUND),
        ] {
            assert_eq!(handle(l, &req(m, &format!("{base}{path}"), b"")).status(), want, "{m} {path}");
        }
        // Another window can't use them.
        let r = handle("plugin-other", &req("GET", &format!("{base}/voices"), b""));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = handle("main", &req("POST", base, br#"{"text":"hi"}"#));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn tts_checks_the_request_before_the_model() {
        let not_ready = || false;
        let long = format!(r#"{{"text":"{}"}}"#, "a".repeat(MAX_TTS_CHARS + 1));
        for (body, want) in [
            (&b"not json"[..], StatusCode::BAD_REQUEST),
            (br#"{"voice":"af_heart"}"#, StatusCode::BAD_REQUEST),
            (br#"{"text":"   "}"#, StatusCode::BAD_REQUEST),
            (long.as_bytes(), StatusCode::BAD_REQUEST),
            (br#"{"text":"hello","voice":"xx_nobody"}"#, StatusCode::BAD_REQUEST),
            (br#"{"text":"hello"}"#, StatusCode::CONFLICT),
            (br#"{"text":"hello","voice":"bm_george","speed":1.5}"#, StatusCode::CONFLICT),
        ] {
            let r = speak(body, not_ready);
            assert_eq!(r.status(), want, "{}", String::from_utf8_lossy(&body[..body.len().min(60)]));
            if want == StatusCode::CONFLICT {
                assert_eq!(r.body(), b"the voice model isn't downloaded yet");
            }
        }
    }
}
