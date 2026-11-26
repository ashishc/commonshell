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
    mac_on(dir, SyncConfig { device_name: Some("Studio".into()), relay: false, ..Default::default() }).await
}

async fn mac_on(dir: &Path, cfg: SyncConfig) -> (Node, Manager) {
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

/// An iroh relay on this machine that only lets in clients with `token`,
/// behind a certificate from a private CA, and that CA as a PEM file.
async fn own_relay(dir: &Path, token: &str) -> (iroh_relay::server::Server, String, std::path::PathBuf) {
    use iroh_relay::server::{Access, AccessControl, CertConfig, ClientRequest, QuicConfig, RelayConfig, ServerConfig, TlsConfig};
    #[derive(Debug)]
    struct Token(String);
    impl AccessControl for Token {
        async fn on_connect(&self, request: &ClientRequest) -> Access {
            if request.auth_token().as_deref() == Some(self.0.as_str()) { Access::Allow } else { Access::Deny { reason: None } }
        }
    }
    let (certs, server_config) = iroh_relay::server::testing::self_signed_tls_certs_and_config();
    let mut relay = RelayConfig::new((std::net::Ipv4Addr::LOCALHOST, 0));
    relay.tls = Some(TlsConfig::new((std::net::Ipv4Addr::LOCALHOST, 0), CertConfig::Manual { server_config }));
    relay.access = Arc::new(Token(token.into()));
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    config.quic = Some(QuicConfig::new((std::net::Ipv4Addr::LOCALHOST, 0)));
    let server = iroh_relay::server::Server::spawn(config).await.unwrap();
    let url = format!("https://{}", server.https_addr().unwrap());
    let b64 = base64::engine::general_purpose::STANDARD.encode(certs[0].as_ref());
    let lines: Vec<&str> = b64.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
    let pem = dir.join("relay-ca.pem");
    std::fs::write(&pem, format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))).unwrap();
    (server, url, pem)
}

#[tokio::test]
async fn pairs_and_talks_through_your_own_relay_only() {
    let dir = tempfile::tempdir().unwrap();
    let (_relay, url, pem) = own_relay(dir.path(), "s3cret-token").await;
    let cfg = SyncConfig {
        device_name: Some("Studio".into()),
        relay: true,
        relay_urls: vec![url.clone()],
        relay_token: Some("s3cret-token".into()),
        relay_ca_file: Some(pem.clone()),
    };
    let (node, _manager) = mac_on(dir.path(), cfg).await;
    let mut invite = node.invite().await.unwrap();
    // The Mac is on the relay, and the code carries it and its token.
    let relay_url: iroh::RelayUrl = url.parse().unwrap();
    assert_eq!(invite.addr.relay_urls().collect::<Vec<_>>(), vec![&relay_url], "{:?}", invite.addr);
    assert_eq!(invite.relay_token.as_deref(), Some("s3cret-token"));
    // Only the relay: the phone can't reach the Mac any other way.
    invite.addr = EndpointAddr::from_parts(invite.addr.id, [iroh::TransportAddr::Relay(relay_url.clone())]);
    let code = invite.encode();

    let roots = vec![rustls_pki_types::CertificateDer::from(
        base64::engine::general_purpose::STANDARD
            .decode(std::fs::read_to_string(&pem).unwrap().lines().filter(|l| !l.starts_with("-----")).collect::<String>())
            .unwrap(),
    )];
    // Without the token the relay turns the phone away, so pairing can't happen.
    let no_token = Relays { urls: vec![url.clone()], token: None };
    let stranger = Device::start_trusting(None, RelayChoice::Own(no_token), roots.clone()).await.unwrap();
    assert!(stranger.pair(&code, "Stranger").await.is_err());

    // The phone learns the relay from the code.
    let decoded = Invite::decode(&code).unwrap();
    let paired = own_relays_of(&decoded.addr, decoded.relay_token).unwrap();
    assert_eq!(paired, Relays { urls: vec![relay_url.to_string()], token: Some("s3cret-token".into()) });
    let phone = Device::start_trusting(None, RelayChoice::Own(paired.clone()), roots).await.unwrap();
    let mac = phone.pair(&code, "Phone (web)").await.unwrap();
    assert_eq!(mac.relays.as_ref(), Some(&paired), "the Mac's relay comes back to keep");
    assert!(node.trust().is_trusted(&phone.id()).unwrap());
    let session = phone.connect(&mac.addr, Duration::from_secs(15)).await.unwrap();
    let list = session.call("list", json!({}), None).await.unwrap();
    assert_eq!(list["sessions"], json!([]));
}

#[test]
fn relay_urls_must_be_https_except_on_this_computer() {
    let r = |u: &str| Relays { urls: vec![u.into()], token: None }.map();
    assert!(r("https://relay.example.com").is_ok());
    assert!(r("http://127.0.0.1:3340").is_ok());
    assert!(r("http://relay.example.com").is_err());
    assert!(r("not a url").is_err());
    assert!(Relays::default().map().is_err());
}
