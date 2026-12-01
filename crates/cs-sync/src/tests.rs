//! Real iroh endpoints on this machine, relays off, so the devices talk over
//! the direct addresses in the invite.

use cs_core::store::GoalContext;

use super::*;

struct Dev {
    node: Node,
    store: SharedStore,
    dir: PathBuf,
}

impl Drop for Dev {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn dev(name: &str) -> Dev {
    let dir = std::env::temp_dir().join(format!("cs-sync-{name}-{}", cs_core::model::new_id()));
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let cfg = SyncConfig {
        device_name: Some(name.into()),
        relay: false,
        ..Default::default()
    };
    let node = Node::start(store.clone(), &dir, &cfg).await.unwrap();
    Dev { node, store, dir }
}

async fn add_goal(d: &Dev, title: &str) {
    d.store
        .lock()
        .await
        .create_goal(title, "", &GoalContext::default())
        .unwrap();
}

async fn titles(d: &Dev) -> Vec<String> {
    let mut t: Vec<String> = d
        .store
        .lock()
        .await
        .goals(true)
        .unwrap()
        .into_iter()
        .map(|g| g.title)
        .collect();
    t.sort();
    t
}

#[tokio::test(flavor = "multi_thread")]
async fn pair_sync_and_revoke() {
    let (laptop, phone, tablet) = (dev("laptop").await, dev("phone").await, dev("tablet").await);
    let alone = laptop.node.devices().await.unwrap();
    assert_eq!(
        (alone.len(), alone[0].this_device, alone[0].name.as_str()),
        (1, true, "laptop")
    );
    add_goal(&laptop, "Ship v1").await;
    add_goal(&phone, "Plan trip").await;

    // Invites survive a round trip through text, and pairing syncs straight away.
    let code = laptop.node.invite().await.unwrap().encode();
    // As a link to the phone web app, it's the same code.
    let link = Invite::decode(&format!("https://commonshell.example/#pair={code}")).unwrap();
    let invite = Invite::decode(&code).unwrap();
    assert_eq!(link, invite);
    assert!(invite.qr_svg().unwrap().starts_with("<?xml"));
    let report = phone.node.join(&invite).await.unwrap();
    assert_eq!(report.peer, laptop.node.id());
    assert_eq!(titles(&phone).await, ["Plan trip", "Ship v1"]);
    assert_eq!(titles(&laptop).await, ["Plan trip", "Ship v1"]);

    // The phone that used the code can use it again (a retry after a lost
    // reply, or the link opened twice); no other device can.
    phone.node.join(&invite).await.unwrap();
    let err = tablet.node.join(&invite).await.unwrap_err();
    assert!(
        format!("{err:#}").contains("already used or has expired"),
        "{err:#}"
    );

    // Later changes flow both ways over the sync protocol alone.
    add_goal(&phone, "Renew passport").await;
    phone.node.sync_with(laptop.node.id()).await.unwrap();
    assert!(
        titles(&laptop)
            .await
            .contains(&"Renew passport".to_string())
    );

    let devices = laptop.node.devices().await.unwrap();
    assert_eq!(devices.len(), 2);
    let me = devices.iter().find(|d| d.this_device).unwrap();
    assert_eq!(me.name, "laptop");
    let other = devices.iter().find(|d| !d.this_device).unwrap();
    assert_eq!(
        (other.name.as_str(), other.last_sync_at.is_some()),
        ("phone", true)
    );

    // The tablet pairs with the laptop and learns about the phone.
    tablet
        .node
        .join(&laptop.node.invite().await.unwrap())
        .await
        .unwrap();
    assert_eq!(titles(&tablet).await.len(), 3);
    assert_eq!(tablet.node.devices().await.unwrap().len(), 3);

    // Revoking the phone on the laptop reaches the tablet on its next sync,
    // and the phone is turned away by both.
    laptop.node.revoke(phone.node.id()).await.unwrap();
    tablet.node.sync_with(laptop.node.id()).await.unwrap();
    let on_tablet = tablet.node.devices().await.unwrap();
    assert!(
        on_tablet
            .iter()
            .find(|d| d.id == phone.node.id())
            .unwrap()
            .revoked_at
            .is_some()
    );
    add_goal(&phone, "Sneaky").await;
    assert!(phone.node.sync_with(laptop.node.id()).await.is_err());
    assert!(!titles(&laptop).await.contains(&"Sneaky".to_string()));
    assert!(tablet.node.sync_with(phone.node.id()).await.is_err());

    // A fresh code from the laptop lets the removed phone back in.
    let again = laptop.node.invite().await.unwrap();
    phone.node.join(&again).await.unwrap();
    phone.node.sync_with(laptop.node.id()).await.unwrap();
    assert!(titles(&laptop).await.contains(&"Sneaky".to_string()));

    // A device can't revoke itself.
    assert!(laptop.node.revoke(laptop.node.id()).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn unpaired_device_is_refused() {
    let (a, stranger) = (dev("a").await, dev("stranger").await);
    add_goal(&a, "Private").await;
    // The stranger knows a's address but never paired: it can't even start,
    // because it doesn't trust a either. Force the dial by trusting a locally.
    {
        let _store = stranger.store.lock().await;
        let mut r = Replica::open(&stranger.dir.join("sync/replica.automerge")).unwrap();
        r.add_device(a.node.id(), "a", Utc::now()).unwrap();
        r.save().unwrap();
        let addr = a.node.endpoint().addr();
        _store
            .save_sync_peer(a.node.id(), &serde_json::to_string(&addr).unwrap())
            .unwrap();
    }
    let err = stranger.node.sync_with(a.node.id()).await.unwrap_err();
    assert!(titles(&stranger).await.is_empty(), "{err:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn invites_can_be_links_to_the_web_app() {
    let d = dev("mac").await;
    let invite = d.node.invite().await.unwrap();
    let link = invite.link("https://pathfinder-app.pages.dev/");
    assert!(link.starts_with("https://pathfinder-app.pages.dev/#pair=cs1."), "{link}");
    assert_eq!(Invite::decode(&link).unwrap(), invite, "the link decodes back to the invite");
    assert!(invite.link_qr_svg("https://x.example").unwrap().starts_with("<?xml"));
}

#[test]
fn bad_codes_are_rejected() {
    assert!(Invite::decode("hello").is_err());
    assert!(Invite::decode("cs1.!!!").is_err());
    assert!(constant_time_eq(b"abc", b"abc"));
    assert!(!constant_time_eq(b"abc", b"abd"));
    assert!(!constant_time_eq(b"abc", b"ab"));
}

/// The phone web app pairs as session only: trusted, never synced with.
#[tokio::test]
async fn session_only_devices_are_trusted_but_not_synced() {
    let mac = dev("mac").await;
    let invite = mac.node.invite().await.unwrap();
    let web = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .bind()
        .await
        .unwrap();
    let conn = web.connect(invite.addr.clone(), ALPN_PAIR).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let req =
        serde_json::json!({"token": invite.token, "name": "Phone (web)", "session_only": true});
    write_frame(&mut send, &serde_json::to_vec(&req).unwrap())
        .await
        .unwrap();
    send.finish().unwrap();
    let reply: PairReply = serde_json::from_slice(&read_frame(&mut recv).await.unwrap()).unwrap();
    assert!(reply.ok, "{:?}", reply.error);
    conn.close(0u32.into(), b"paired");

    let id = web.id().to_string();
    assert!(mac.node.trust().is_trusted(&id).unwrap());
    let synced = mac.node.sync_all().await.unwrap();
    assert!(synced.iter().all(|(p, _)| p != &id), "{synced:?}");
    // It's listed among the devices, so it can be removed like any other.
    assert!(mac.node.devices().await.unwrap().iter().any(|d| d.id == id));
}

/// Versions before the rename: a phone web app that pairs over the old
/// protocol name, with a code under the old prefix, still pairs.
#[tokio::test]
async fn an_older_phone_web_app_still_pairs() {
    let mac = dev("mac").await;
    let invite = mac.node.invite().await.unwrap();
    let code = invite.encode().replacen("cs1.", cs_core::legacy::INVITE_PREFIX, 1);
    assert_eq!(Invite::decode(&code).unwrap(), invite, "the old prefix still decodes");
    let web = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).bind().await.unwrap();
    let conn = web.connect(invite.addr.clone(), cs_core::legacy::ALPN_PAIR).await.unwrap();
    assert_eq!(conn.alpn(), cs_core::legacy::ALPN_PAIR);
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let req = serde_json::json!({"token": invite.token, "name": "Old phone", "session_only": true});
    write_frame(&mut send, &serde_json::to_vec(&req).unwrap()).await.unwrap();
    send.finish().unwrap();
    let reply: PairReply = serde_json::from_slice(&read_frame(&mut recv).await.unwrap()).unwrap();
    assert!(reply.ok, "{:?}", reply.error);
    assert!(mac.node.trust().is_trusted(&web.id().to_string()).unwrap());
}

/// A device on a version before the rename only knows the old protocol
/// names: a new device still reaches it, and new devices use the new name.
#[tokio::test]
async fn old_and_new_protocol_names_both_connect() {
    #[derive(Debug, Clone)]
    struct Hold;
    impl ProtocolHandler for Hold {
        async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
            conn.closed().await;
            Ok(())
        }
    }
    let bind = || Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).bind();
    let old = Router::builder(bind().await.unwrap()).accept(cs_core::legacy::ALPN_SYNC, Hold).spawn();
    let new = accept_compat(Router::builder(bind().await.unwrap()), ALPN_SYNC, Hold).spawn();
    let me = bind().await.unwrap();
    let to_old = connect_compat(&me, old.endpoint().addr(), ALPN_SYNC).await.unwrap();
    assert_eq!(to_old.alpn(), cs_core::legacy::ALPN_SYNC);
    let to_new = connect_compat(&me, new.endpoint().addr(), ALPN_SYNC).await.unwrap();
    assert_eq!(to_new.alpn(), ALPN_SYNC, "the new name is preferred");
    let from_old = me.connect(new.endpoint().addr(), cs_core::legacy::ALPN_SYNC).await.unwrap();
    assert_eq!(from_old.alpn(), cs_core::legacy::ALPN_SYNC);
}
