//! The web app's link against the real Mac side (`cs_sync` pairing and
//! `cs_remote::SessionServer`), as two endpoints on this machine with relays
//! off. `claude` is a stand-in script.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cs_core::config::SyncConfig;
use cs_core::store::Store;
use cs_remote::{History, LiveFeed, SessionServer};
use cs_session::{Manager, SessionEvent, Settings, Sink};
use cs_sync::{Node, SharedStore};
use serde_json::json;
use tokio::sync::{Mutex, broadcast};

use super::*;

fn fake_claude(dir: &Path) -> String {
    let path = dir.join("claude");
    std::fs::write(
        &path,
        r#"#!/bin/sh
case "$*" in *--no-session-persistence*) exit 0 ;; esac
while IFS= read -r line; do
  echo '{"type":"system","subtype":"init"}'
  echo '{"type":"assistant","message":{"content":[{"type":"text","text":"hello from the Mac"}]}}'
  echo '{"type":"result","is_error":false,"result":"ok","permission_denials":[]}'
done
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path.to_string_lossy().into_owned()
}

async fn mac(dir: &Path) -> (Node, Manager) {
    let (tx, _) = broadcast::channel::<SessionEvent>(1024);
    let fanout = tx.clone();
    let sink: Sink = Arc::new(move |e| {
        let _ = fanout.send(e);
    });
    let manager = Manager::open(dir.join("sessions"), sink).unwrap();
    // Chat sessions here start in folders under `dir`: trust it, or they wait for the question.
    manager.trust_folder(&dir.to_string_lossy()).unwrap();
    manager
        .set_settings(Settings {
            mode: cs_session::Mode::Chat,
            claude_path: Some(fake_claude(dir)),
            auto_titles: false,
            ..Settings::default()
        })
        .unwrap();
    let m = manager.clone();
    let history: History = Arc::new(|_, _| Box::pin(async { anyhow::bail!("no test runs") }));
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let cfg = SyncConfig {
        device_name: Some("Studio".into()),
        relay: false,
    };
    let node = Node::start_with(store, &dir.join("mac"), &cfg, move |router, trust| {
        router.accept(
            ALPN_SESSION,
            SessionServer::new(m, tx, trust).with_microbrowser(LiveFeed::new(), history),
        )
    })
    .await
    .unwrap();
    (node, manager)
}

#[tokio::test]
async fn pairs_as_session_only_and_continues_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let (node, _manager) = mac(dir.path()).await;

    let phone = Device::start_with(None, false).await.unwrap();
    // The code may come bare or as a link to the web app.
    let code = format!(
        "https://commonshell.example/#pair={}",
        node.invite().await.unwrap().encode()
    );
    let paired = phone.pair(&code, "Phone (web)").await.unwrap();
    assert_eq!(paired.name, "Studio");
    assert!(node.trust().is_trusted(&phone.id()).unwrap());
    // A pairing code pairs one device: the same phone asking again (a page
    // that fetched the link twice) is fine, any other device is refused.
    assert!(phone.pair(&code, "again").await.is_ok());
    let other = Device::start_with(None, false).await.unwrap();
    assert!(other.pair(&code, "Other phone").await.is_err());
    assert!(!node.trust().is_trusted(&other.id()).unwrap());
    // The Mac never tries to sync with it.
    assert!(node.sync_all().await.unwrap().is_empty());

    // The same identity comes back from its saved key.
    let phone = Device::start_with(Some(phone.secret()), false)
        .await
        .unwrap();
    let session = phone
        .connect(&paired.addr, Duration::from_secs(10))
        .await
        .unwrap();
    let list = session.call("list", json!({}), None).await.unwrap();
    assert_eq!(list["sessions"], json!([]));
    assert!(
        session.call("set_settings", json!({}), None).await.is_err(),
        "not a phone command"
    );

    // Start a session and talk to it: the reply arrives as a pushed event.
    let cwd = dir.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let created = session
        .call("create", json!({"cwd": cwd}), None)
        .await
        .unwrap();
    let id = created["session"]["id"].as_str().unwrap().to_string();
    session
        .call("send", json!({"id": id, "text": "hi"}), None)
        .await
        .unwrap();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(20), "no reply event");
        let event = timeout(Duration::from_secs(20), session.next_event())
            .await
            .unwrap()
            .unwrap();
        if event["type"] == "chat" && event["item"]["text"] == "hello from the Mac" {
            break;
        }
    }
    session
        .call("close", json!({"id": id}), None)
        .await
        .unwrap();
    session.close();
}

#[tokio::test]
async fn an_unpaired_device_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (node, _manager) = mac(dir.path()).await;
    let addr = node.invite().await.unwrap().addr;
    let stranger = Device::start_with(None, false).await.unwrap();
    let result = async {
        let session = stranger.connect(&addr, Duration::from_secs(10)).await?;
        let call = session
            .call("list", json!({}), Some(Duration::from_secs(5)))
            .await;
        anyhow::Ok((call, session))
    }
    .await;
    // Refused while connecting, or on the first call.
    if let Ok((call, session)) = result {
        assert!(call.is_err());
        assert!(session.was_refused() || session.is_closed());
    }
}

/// The names from before the rename agree with the Mac side's.
#[test]
fn old_names_agree_with_cs_core() {
    use cs_core::legacy as core;
    assert_eq!(crate::legacy::ALPN_PAIR, core::ALPN_PAIR);
    assert_eq!(crate::legacy::ALPN_SESSION, core::ALPN_SESSION);
    assert_eq!(crate::legacy::INVITE_PREFIX, core::INVITE_PREFIX);
    assert_eq!(core::old_alpn(crate::ALPN_PAIR), Some(core::ALPN_PAIR));
    assert_eq!(core::old_alpn(crate::ALPN_SESSION), Some(core::ALPN_SESSION));
}

#[tokio::test]
async fn an_agent_with_the_code_reaches_the_browser_and_others_are_refused() {
    let browser = Arc::new(Device::start_with(None, false).await.unwrap());
    let code = browser.listen("s3cret-token", "Ana's Chrome").await.unwrap();
    assert!(code.starts_with(LINK_PREFIX));
    let server = {
        let browser = browser.clone();
        tokio::spawn(async move {
            let agent = browser.accept().await.unwrap();
            assert_eq!(agent.client(), "Claude Code");
            let req = agent.next_request().await.unwrap();
            assert_eq!(req["name"], "test_call");
            agent.reply(req["id"].as_u64().unwrap(), Ok(json!({"echo": req["args"]}))).await.unwrap();
            assert!(agent.next_request().await.is_none(), "the agent left");
        })
    };

    // A wrong token is refused (the accept loop keeps waiting).
    let mut bad = LinkCode::decode(&code).unwrap();
    bad.token = "guess".into();
    let intruder = Device::start_with(None, false).await.unwrap();
    let err = intruder.dial(&bad.encode(), "x", Duration::from_secs(10)).await.err().unwrap();
    assert!(format!("{err:#}").contains("wrong connection code"), "{err:#}");

    let agent = Device::start_with(None, false).await.unwrap();
    let (session, name) = agent.dial(&code, "Claude Code", Duration::from_secs(10)).await.unwrap();
    assert_eq!(name, "Ana's Chrome");
    let v = session.call("test_call", json!({"x": 1}), None).await.unwrap();
    assert_eq!(v["echo"]["x"], 1);
    session.close();
    tokio::time::timeout(Duration::from_secs(10), server).await.unwrap().unwrap();
    assert!(LinkCode::decode("cs1.abc").is_err());
}
