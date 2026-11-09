//! `pf serve`: the app UI in a browser, backed by the same API as the Tauri
//! shell. Binds to localhost only. Every API call must carry the per-run token
//! that is injected into index.html, so other websites can't drive it (CSRF),
//! and the Host header must be local (DNS rebinding).

use std::path::{Component, Path as FsPath, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use pf_core::llm::Router;
use pf_core::store::Store;
use pf_sync::{Node, SharedStore};
use rand::RngExt;
use serde_json::{Value, json};
use tokio::sync::Mutex;

const AUTO_SYNC_EVERY: std::time::Duration = std::time::Duration::from_secs(60);
const TOKEN_META: &str = r#"<meta name="pf-token" content="">"#;

struct AppState {
    store: SharedStore,
    router: Router,
    token: String,
    static_dir: Option<PathBuf>,
    sync: Option<Arc<Node>>,
}

pub async fn serve(
    store: Store,
    router: Router,
    static_dir: Option<PathBuf>,
    port: u16,
    sync: bool,
) -> Result<()> {
    let token: String = (0..32)
        .map(|_| format!("{:x}", rand::rng().random_range(0..16u8)))
        .collect();
    let store: SharedStore = Arc::new(Mutex::new(store));
    let sync = if sync {
        match crate::sync::start(store.clone()).await {
            Ok(node) => Some(Arc::new(node)),
            Err(e) => {
                eprintln!("sync is off: {e:#}");
                None
            }
        }
    } else {
        None
    };
    // Detached: it stops when the server exits.
    let _ = sync.as_ref().map(|n| n.spawn_auto_sync(AUTO_SYNC_EVERY));
    let state = Arc::new(AppState {
        store,
        router,
        token,
        static_dir,
        sync,
    });
    let app = axum::Router::new()
        .route("/api/{name}", post(api))
        .fallback(static_file)
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .context("binding 127.0.0.1")?;
    // Tests and scripts read this line to find the port.
    println!(
        "Serving on http://127.0.0.1:{}",
        listener.local_addr()?.port()
    );
    axum::serve(listener, app).await?;
    Ok(())
}

fn local_host(headers: &HeaderMap) -> bool {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(n, _)| n);
    matches!(name, "127.0.0.1" | "localhost")
}

async fn api(
    State(st): State<Arc<AppState>>,
    Path(name): Path<String>,
    headers: HeaderMap,
    Json(args): Json<Value>,
) -> Response {
    let token_ok =
        headers.get("x-pf-token").and_then(|t| t.to_str().ok()) == Some(st.token.as_str());
    if !token_ok || !local_host(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"ok": false, "error": "forbidden"})),
        )
            .into_response();
    }
    let result = match pf_sync::api::dispatch(st.sync.as_deref(), &name, &args).await {
        Some(r) => r,
        None => pf_core::api::dispatch(&mut *st.store.lock().await, &st.router, &name, &args).await,
    };
    match result {
        Ok(value) => Json(json!({"ok": true, "value": value})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

async fn static_file(State(st): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if !local_host(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(dir) = &st.static_dir else {
        return (
            StatusCode::NOT_FOUND,
            "pf serve was started without --static",
        )
            .into_response();
    };
    let rel = FsPath::new(uri.path().trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut path = dir.join(rel);
    // Single-page app: unknown paths get index.html.
    if !path.is_file() {
        path = dir.join("index.html");
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ctype = match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("json") => "application/json",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    if path.file_name().is_some_and(|n| n == "index.html") {
        let html = String::from_utf8_lossy(&bytes).replace(
            TOKEN_META,
            &format!(r#"<meta name="pf-token" content="{}">"#, st.token),
        );
        return (
            [
                (header::CONTENT_TYPE, ctype),
                (header::CACHE_CONTROL, "no-store"),
            ],
            html,
        )
            .into_response();
    }
    ([(header::CONTENT_TYPE, ctype)], bytes).into_response()
}
