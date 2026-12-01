//! A stand-in Mac for testing the phone web app end to end: the real pairing
//! and session protocols (relays on, as a browser needs), web push, and a
//! chat session whose `claude` is a script that answers "hello from the Mac",
//! with a command and wide content (long lines, a table) to check phone layout.
//! It also takes browsers paired through the Commonshell extension, and answers
//! `remote_browser` requests on <state dir>/live.sock like the app does, so
//! `COMMONSHELL_HOME=<state dir> cs test --target remote` runs against it.
//! Prints a pairing code, then serves until stopped.
//!
//! cargo run -p cs-web --example test_mac -- <state dir>

use std::path::PathBuf;
use std::sync::Arc;

use cs_core::config::SyncConfig;
use cs_core::store::Store;
use cs_remote::{History, LiveFeed, Push, RemoteBrowsers, SessionServer};
use cs_session::{Manager, SessionEvent, Settings, Sink};
use cs_sync::{Node, SharedStore};
use tokio::sync::{Mutex, broadcast};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/test-mac".into()),
    );
    std::fs::create_dir_all(dir.join("work"))?;
    let dir = dir.canonicalize()?;
    let claude = dir.join("claude");
    std::fs::write(
        &claude,
        r#"#!/bin/sh
case "$*" in *--no-session-persistence*) exit 0 ;; esac
while IFS= read -r line; do
  echo '{"type":"system","subtype":"init"}'
  printf '%s\n' '{"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cd /Users/someone/code/a-project-with-a-long-name/apps/desktop/src/components && npm run build -- --some-long-flag=value --another-long-flag=another-value"}}]}}'
  printf '%s\n' '{"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy", "is_error": false}]}}'
  printf '%s\n' '{"type": "assistant", "message": {"content": [{"type": "text", "text": "hello from the Mac\n\nA long unbroken token: xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n\nA link: https://example.com/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/a/\n\nA path: `/Users/someone/code/a-project-with-a-long-name/apps/desktop/src/components/AVeryLongComponentFileName.tsx`\n\n```sh\ncargo build -q -p cs-desktop -p cs-cli --features some-feature,another-feature && ./target/debug/cs-desktop --flag value\n```\n\n| Column one | Column two | Column three | Column four | Column five |\n|---|---|---|---|---|\n| some cell text | more cell text | yet more text | and more text | the last cell |\n"}]}}'
  echo '{"type":"result","is_error":false,"result":"ok","permission_denials":[]}'
done
"#,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::write(
        dir.join("work/README.md"),
        "# Test project\n\nServed by the test Mac.\n",
    )?;

    let (tx, _) = broadcast::channel::<SessionEvent>(1024);
    let fanout = tx.clone();
    let sink: Sink = Arc::new(move |e| {
        let _ = fanout.send(e);
    });
    let manager = Manager::open(dir.join("sessions"), sink)?;
    // Chat sessions ask before starting in a folder that isn't trusted (see
    // cs_session::trust): the test's own folder is.
    manager.trust_folder(&dir.join("work").to_string_lossy())?;
    manager.set_settings(Settings {
        mode: cs_session::Mode::Chat,
        claude_path: Some(claude.to_string_lossy().into_owned()),
        auto_titles: false,
        ..Settings::default()
    })?;
    if manager.list().is_empty() {
        let s = manager.create(Some(dir.join("work").to_string_lossy().into_owned()))?;
        manager.rename(&s.id, "Test session")?;
        // The Files tab lists only what the session touched: count README.md
        // as made there, as if it was created in the Files panel.
        manager.note_made(&s.id, &[dir.join("work/README.md").to_string_lossy().into_owned()]);
    }
    let push = Push::open(&dir.join("push"))?;
    let history: History = Arc::new(|_, _| Box::pin(async { anyhow::bail!("no test runs") }));
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory()?));
    let cfg = SyncConfig {
        device_name: Some("Test Mac".into()),
        relay: true,
        ..Default::default()
    };
    let browsers = RemoteBrowsers::new();
    #[cfg(unix)]
    serve_live_socket(&dir.join("live.sock"), browsers.clone())?;
    let m = manager.clone();
    let node = Node::start_with(store, &dir.join("node"), &cfg, move |router, trust| {
        push.spawn(trust.clone(), tx.subscribe());
        router.accept(
            cs_remote::ALPN_SESSION,
            SessionServer::new(m, tx, trust)
                .with_microbrowser(LiveFeed::new(), history)
                .with_push(push)
                .with_remote_browsers(browsers),
        )
    })
    .await?;
    println!("PAIR {}", node.invite().await?.encode());
    tokio::signal::ctrl_c().await?;
    manager.shutdown();
    Ok(())
}

/// The app's `live.sock`, only for `remote_browser` requests: one JSON line in,
/// one answer line out.
#[cfg(unix)]
fn serve_live_socket(path: &std::path::Path, browsers: Arc<RemoteBrowsers>) -> anyhow::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let _ = std::fs::remove_file(path);
    let listener = tokio::net::UnixListener::bind(path)?;
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let browsers = browsers.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                    if event["type"] != "remote_browser" {
                        continue;
                    }
                    let answer = browsers.serve_request(&event).await;
                    if write.write_all(format!("{answer}\n").as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Ok(())
}
