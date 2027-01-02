//! Real iroh endpoints on this machine, relays off, so devices talk over the
//! direct addresses in invites and sync messages.

use cs_core::config::SyncConfig;
use cs_core::store::Store;
use cs_memory::Kind;
use cs_sync::{Node, SharedStore};
use tokio::sync::Mutex;

use super::*;

struct Dev {
    node: Node,
    teams: Arc<Teams>,
    dir: PathBuf,
}

impl Drop for Dev {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Dev {
    fn ep(&self) -> &Endpoint {
        self.node.endpoint()
    }

    fn ledger(&self) -> Ledger {
        Ledger::open(&self.dir.join("ledger.db")).unwrap()
    }

    /// A learning recorded on this device, with its space said.
    fn learn(&self, space: Space, text: &str) -> Episode {
        let e = Episode::new("whoever", space, Kind::Worked, Some("app".into()), text);
        if space == Space::Private {
            cs_memory::share::keep_private(&self.ledger(), text).unwrap();
        }
        self.ledger().insert(&e, Origin::Local, None).unwrap();
        e
    }

    /// Team learnings this device holds: (author, text), sorted.
    fn team_learnings(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self
            .ledger()
            .all(Some(Space::Team))
            .unwrap()
            .into_iter()
            .map(|e| (e.author, e.text))
            .collect();
        v.sort();
        v
    }

    fn invite(&self, team: &str, role: Role) -> Link {
        // Through text and back, like a pasted link.
        Link::decode(
            &self
                .teams
                .invite(team, role, self.ep().addr())
                .unwrap()
                .encode(),
        )
        .unwrap()
    }
}

async fn dev(name: &str) -> Dev {
    let dir = std::env::temp_dir().join(format!("cs-team-{name}-{}", uuid::Uuid::new_v4()));
    let teams = Arc::new(Teams::open(&dir, dir.join("ledger.db")).unwrap());
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let cfg = SyncConfig {
        device_name: Some(name.into()),
        relay: false,
        ..Default::default()
    };
    let handler = teams.handler();
    let node = Node::start_with(store, &dir, &cfg, move |router, _| {
        router.accept(ALPN, handler)
    })
    .await
    .unwrap();
    assert_eq!(node.id(), teams.id(), "teams sign with the device key");
    Dev { node, teams, dir }
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn create_invite_join_share_and_remove() {
    let (alice, bob, carol) = (dev("alice").await, dev("bob").await, dev("carol").await);

    // Alice records a team learning before there is a team, then creates one:
    // the learning goes to it.
    alice.learn(Space::Team, "use rustfmt on touched files");
    alice.learn(Space::Private, "my secret");
    let team = alice.teams.create("Payments", "Alice").unwrap();
    assert_eq!(team.role, Some(Role::Admin));
    let t = team.id.clone();

    // Bob joins with an invite and gets the learning, under Alice's name.
    let link = alice.invite(&t, Role::Member);
    let report = bob.teams.join(bob.ep(), &link, "Bob").await.unwrap();
    assert_eq!(report.received, 1);
    assert_eq!(
        bob.team_learnings(),
        [pair("Alice", "use rustfmt on touched files")]
    );
    let on_bob = bob.teams.view(&t).unwrap();
    assert_eq!(
        (on_bob.name.as_str(), on_bob.role),
        ("Payments", Some(Role::Member))
    );
    assert_eq!(on_bob.members.len(), 2);
    // Private learnings never leave.
    assert!(
        !bob.ledger()
            .all(None)
            .unwrap()
            .iter()
            .any(|e| e.text == "my secret")
    );

    // The invite works once.
    let err = carol
        .teams
        .join(carol.ep(), &link, "Carol")
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("already used"), "{err:#}");

    // A member can't invite, remove or change roles.
    assert!(bob.teams.invite(&t, Role::Member, bob.ep().addr()).is_err());
    assert!(bob.teams.remove(&t, alice.teams.id()).is_err());
    assert!(bob.teams.set_role(&t, bob.teams.id(), Role::Admin).is_err());

    // Bob shares something; Alice gets it when either syncs.
    bob.learn(Space::Team, "cs-core tests need --release");
    let r = bob
        .teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    assert_eq!((r.sent, r.received), (1, 0));
    assert_eq!(
        alice.team_learnings(),
        [
            pair("Alice", "use rustfmt on touched files"),
            pair("Bob", "cs-core tests need --release")
        ]
    );

    // Alice makes Bob an admin; Bob invites Carol, who joins through Bob
    // and gets everything, Alice's learnings included.
    alice
        .teams
        .set_role(&t, bob.teams.id(), Role::Admin)
        .unwrap();
    bob.teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    assert_eq!(bob.teams.view(&t).unwrap().role, Some(Role::Admin));
    let link = bob.invite(&t, Role::Member);
    carol.teams.join(carol.ep(), &link, "Carol").await.unwrap();
    assert_eq!(carol.team_learnings().len(), 2);
    assert_eq!(carol.teams.view(&t).unwrap().members.len(), 3);

    // Alice can't remove Carol before she hears Carol joined (through Bob).
    assert!(alice.teams.remove(&t, carol.teams.id()).is_err());
    alice
        .teams
        .sync_with(alice.ep(), &t, bob.teams.id())
        .await
        .unwrap();
    assert_eq!(alice.teams.view(&t).unwrap().members.len(), 3);

    // Alice removes Carol. Once Bob hears of it, he turns Carol away, and
    // what she shares afterwards reaches no one.
    alice.teams.remove(&t, carol.teams.id()).unwrap();
    bob.teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    carol.learn(Space::Team, "sneaky");
    let err = carol
        .teams
        .sync_with(carol.ep(), &t, bob.teams.id())
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("not a member"), "{err:#}");
    assert!(!bob.team_learnings().iter().any(|(_, t)| t == "sneaky"));
    // Carol learns she is out when she next talks to anyone who knows.
    assert!(carol.teams.sync_team(carol.ep(), &t).await.is_ok());
    let err = carol
        .teams
        .sync_with(carol.ep(), &t, alice.teams.id())
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("not a member"), "{err:#}");

    // Bob's status shows when he last synced with Alice.
    let alice_on_bob = bob
        .teams
        .view(&t)
        .unwrap()
        .members
        .into_iter()
        .find(|m| m.name == "Alice")
        .unwrap();
    assert!(alice_on_bob.last_sync_at.is_some() && alice_on_bob.last_error.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn learnings_spread_through_whoever_is_online() {
    let (alice, bob, carol) = (dev("alice").await, dev("bob").await, dev("carol").await);
    let t = alice.teams.create("T", "Alice").unwrap().id;
    bob.teams
        .join(bob.ep(), &alice.invite(&t, Role::Member), "Bob")
        .await
        .unwrap();
    carol
        .teams
        .join(carol.ep(), &alice.invite(&t, Role::Member), "Carol")
        .await
        .unwrap();

    // Carol shares with Alice; Alice goes offline; Bob still gets it from…
    // nobody yet. Once Bob syncs with Alice he has it, and Carol's name.
    carol.learn(Space::Team, "from carol");
    carol
        .teams
        .sync_with(carol.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    bob.teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    assert!(bob.team_learnings().contains(&pair("Carol", "from carol")));

    // Bob learns of Carol (address included) from Alice and can sync with her directly.
    bob.learn(Space::Team, "from bob");
    alice.node.shutdown().await;
    let t0 = std::time::Instant::now();
    bob.teams
        .sync_with(bob.ep(), &t, carol.teams.id())
        .await
        .unwrap();
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "a sync takes {:?}",
        t0.elapsed()
    );
    assert!(carol.team_learnings().contains(&pair("Bob", "from bob")));
    // Syncing with an offline member fails cleanly and is recorded.
    assert!(
        bob.teams
            .sync_with(bob.ep(), &t, alice.teams.id())
            .await
            .is_err()
    );
    let a = bob
        .teams
        .view(&t)
        .unwrap()
        .members
        .into_iter()
        .find(|m| m.name == "Alice")
        .unwrap();
    assert!(a.last_error.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn forged_and_foreign_learnings_are_dropped() {
    let (alice, bob) = (dev("alice").await, dev("bob").await);
    let t = alice.teams.create("T", "Alice").unwrap().id;
    bob.teams
        .join(bob.ep(), &alice.invite(&t, Role::Member), "Bob")
        .await
        .unwrap();
    bob.learn(Space::Team, "real");
    bob.teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    let real = bob.ledger().all(Some(Space::Team)).unwrap().pop().unwrap();
    let state = alice.teams.load(&t).unwrap().log.state();

    // Edited after signing.
    let mut edited = real.clone();
    edited.uuid = uuid::Uuid::new_v4().to_string();
    edited.text = "fake".into();
    // Signed by someone who was never in the team.
    let stranger = SecretKey::generate();
    let mut outsider = real.clone();
    outsider.uuid = uuid::Uuid::new_v4().to_string();
    outsider.by = Some(stranger.public().to_string());
    outsider.sig = Some(log::sign(&stranger, &outsider.signed_bytes()));
    // For another team, or private.
    let mut foreign = real.clone();
    foreign.uuid = uuid::Uuid::new_v4().to_string();
    foreign.team = Some(uuid::Uuid::new_v4().to_string());
    let mut private = real.clone();
    private.uuid = uuid::Uuid::new_v4().to_string();
    private.space = Space::Private;
    // Claiming to be by Alice: signed by Bob's key but `by` says Alice.
    let mut impostor = real.clone();
    impostor.uuid = uuid::Uuid::new_v4().to_string();
    impostor.by = Some(alice.teams.id().to_string());

    let n = alice
        .teams
        .import(
            &t,
            &state,
            vec![edited, outsider, foreign, private, impostor],
        )
        .unwrap();
    assert_eq!(n, 0);
    assert_eq!(alice.team_learnings(), [pair("Bob", "real")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn which_team_a_learning_goes_to() {
    let alice = dev("alice").await;
    assert_eq!(alice.teams.team_for_learning(None).unwrap(), None);
    let a = alice.teams.create("Payments", "Alice").unwrap().id;
    assert_eq!(
        alice.teams.team_for_learning(None).unwrap(),
        Some(a.clone())
    );
    let b = alice.teams.create("Platform", "Alice").unwrap().id;
    let err = alice.teams.team_for_learning(None).unwrap_err();
    assert!(err.to_string().contains("Payments, Platform"), "{err}");
    assert_eq!(
        alice.teams.team_for_learning(Some("platform")).unwrap(),
        Some(b.clone())
    );
    assert_eq!(
        alice.teams.team_for_learning(Some(&a)).unwrap(),
        Some(a.clone())
    );
    assert!(alice.teams.team_for_learning(Some("Nope")).is_err());

    // A learning tagged for one team is only offered to that team.
    let mut e = Episode::new("me", Space::Team, Kind::Note, None, "for platform");
    e.team = Some(b.clone());
    alice.ledger().insert(&e, Origin::Local, None).unwrap();
    let state_a = alice.teams.load(&a).unwrap().log.state();
    let state_b = alice.teams.load(&b).unwrap().log.state();
    assert!(alice.teams.prepare(&a, &state_a).unwrap().is_empty());
    let offered = alice.teams.prepare(&b, &state_b).unwrap();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].author, "Alice");

    // Leaving: the last admin of a team with others can't; alone, can.
    alice.teams.leave(&b).unwrap();
    assert_eq!(alice.teams.view(&b).unwrap().role, None);
    assert_eq!(alice.teams.team_for_learning(None).unwrap(), Some(a));
    alice.teams.forget(&b).unwrap();
    assert_eq!(alice.teams.list().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_and_bad_links_are_refused() {
    let (alice, stranger) = (dev("alice").await, dev("stranger").await);
    let t = alice.teams.create("T", "Alice").unwrap().id;
    let link = alice.invite(&t, Role::Member);

    // A link that was edited (say, to admin) no longer verifies.
    let mut edited = link.clone();
    edited.grant.role = Role::Admin;
    assert!(Link::decode(&edited.encode()).is_err());
    assert!(Link::decode("cs://team/!!!").is_err());
    // A link made before the rename still opens.
    let old = link.encode().replacen("cs://team/", cs_core::legacy::TEAM_LINK_PREFIX, 1);
    assert_eq!(Link::decode(&old).unwrap(), link);
    assert!(Link::decode("https://example.com").is_err());

    // A stranger who knows the team id but has no invite gets nothing.
    let req = Request::empty(&t);
    let err = stranger
        .teams
        .ask(stranger.ep(), &alice.ep().addr(), &req)
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("not in that team")
            || format!("{err:#}").contains("not a member"),
        "{err:#}"
    );
    // Nor with a path for a team id.
    let mut bad = req;
    bad.team = "../../etc/passwd".into();
    assert!(
        stranger
            .teams
            .ask(stranger.ep(), &alice.ep().addr(), &bad)
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_backup_and_restore() {
    let (alice, bob, carol) = (dev("alice").await, dev("bob").await, dev("carol").await);
    let t = alice.teams.create("Payments", "Alice").unwrap().id;
    bob.teams
        .join(bob.ep(), &alice.invite(&t, Role::Member), "Bob")
        .await
        .unwrap();
    alice.learn(Space::Team, "secret sauce: retry webhooks three times");
    bob.learn(Space::Team, "use the local npm mirror");
    bob.teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();

    // Members share one backup key; it travelled with sync.
    let key = alice.teams.recovery_key(&t).unwrap();
    assert!(key.starts_with("cskey1."));
    assert_eq!(bob.teams.recovery_key(&t).unwrap(), key);

    // Alice backs up to a folder (as a cloud drive would sync). Nothing in it is readable.
    let drive = tempfile::tempdir().unwrap();
    alice.teams.set_backup(&t, Some(drive.path())).unwrap();
    let file = alice
        .teams
        .backup(&t, false)
        .unwrap()
        .expect("first backup writes");
    let raw = std::fs::read(&file).unwrap();
    assert!(raw.starts_with(b"CSBK1\n"));
    let text = String::from_utf8_lossy(&raw);
    assert!(
        !text.contains("secret sauce") && !text.contains("Alice") && !text.contains("Payments")
    );
    // Nothing changed: no new snapshot. Status is shown.
    assert!(alice.teams.backup(&t, false).unwrap().is_none());
    let v = alice.teams.view(&t).unwrap().backup.unwrap();
    assert!(v.last_at.is_some() && v.last_error.is_none());

    // Every device lost: Carol restores from the folder with the key, into a
    // new team of the same name, and gets both learnings.
    let r = carol.teams.restore(drive.path(), &key, "Carol").unwrap();
    assert!(r.new_team);
    assert_eq!(r.learnings, 2);
    let restored = carol.teams.view(&r.team).unwrap();
    assert_eq!(
        (restored.name.as_str(), restored.role),
        ("Payments", Some(Role::Admin))
    );
    let texts: Vec<String> = carol
        .ledger()
        .all(Some(Space::Team))
        .unwrap()
        .into_iter()
        .map(|e| e.text)
        .collect();
    assert!(
        texts.contains(&"use the local npm mirror".to_string()),
        "{texts:?}"
    );

    // A wrong or damaged key opens nothing.
    let other = Teams::open(&carol.dir.join("x"), carol.dir.join("x.db")).unwrap();
    let wrong = format!("cskey1.{t}.{}", key.rsplit('.').nth(1).unwrap())
        + "."
        + &URL_SAFE_NO_PAD.encode([7u8; 32]);
    let err = other.restore(drive.path(), &wrong, "X").unwrap_err();
    assert!(format!("{err:#}").contains("doesn't open"), "{err:#}");
    assert!(other.restore(drive.path(), "cskey1.nope", "X").is_err());

    // Restoring where the team still is adds nothing twice.
    let again = alice.teams.restore(&file, &key, "Alice").unwrap();
    assert!(!again.new_team);
    assert_eq!(again.learnings, 0);

    // After Bob is removed, the next backup uses a new key that Bob never got.
    alice.teams.remove(&t, bob.teams.id()).unwrap();
    let file2 = alice.teams.backup(&t, false).unwrap().expect("key changed");
    let new_key = alice.teams.recovery_key(&t).unwrap();
    assert_ne!(new_key, key);
    let header = |p: &Path| {
        let raw = std::fs::read(p).unwrap();
        let line = raw[6..].split(|b| *b == b'\n').next().unwrap().to_vec();
        String::from_utf8(line).unwrap()
    };
    let new_id = new_key.split('.').nth(2).unwrap();
    assert!(header(&file2).contains(new_id) && !header(&file).contains(new_id));
    // Bob's old key still finds only the old snapshot, never the new one.
    let r = other.restore(drive.path(), &key, "Bob").unwrap();
    assert_eq!(r.file, file);

    // Turning backup off.
    alice.teams.set_backup(&t, None).unwrap();
    assert!(alice.teams.view(&t).unwrap().backup.is_none());
    assert!(alice.teams.backup(&t, true).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn library_shared_peer_to_peer() {
    let (alice, bob, carol) = (dev("alice").await, dev("bob").await, dev("carol").await);
    let t = alice.teams.create("Payments", "Alice").unwrap().id;
    bob.teams
        .join(bob.ep(), &alice.invite(&t, Role::Member), "Bob")
        .await
        .unwrap();

    // Alice adds a folder to the library (it goes to her only team).
    let src = tempfile::tempdir().unwrap();
    std::fs::write(
        src.path().join("retry.rs"),
        "/// Retries a failed webhook delivery three times with exponential backoff.\nfn retry_webhook() {}\n",
    )
    .unwrap();
    std::fs::write(src.path().join("README.md"), "# Payments service\n").unwrap();
    {
        let mut lib = alice.teams.library().unwrap();
        cs_library::build::add(&mut lib, src.path(), Some("payments"), None, None).unwrap();
    }

    // Bob syncs: he gets the collection and its search index, not the files.
    let r = bob
        .teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    assert_eq!(r.collections, 1, "{r:?}");
    let lib = bob.teams.library().unwrap();
    let m = lib
        .store
        .manifest("payments")
        .unwrap()
        .expect("collection arrived");
    assert_eq!(m.author, "Alice");
    let hits = cs_library::search::search(&lib, "webhook retry backoff", 3, None).unwrap();
    assert_eq!(hits[0].path, "retry.rs", "{hits:?}");
    let sha = m
        .files
        .iter()
        .find(|f| f.path == "retry.rs")
        .unwrap()
        .sha256
        .clone();
    assert!(
        lib.cached_blob(&sha).is_none(),
        "contents stay with Alice until needed"
    );

    // Bob reads the file: fetched from Alice on demand.
    let bytes = bob.teams.fetch_blob(bob.ep(), &sha).await.unwrap();
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .contains("fn retry_webhook")
    );

    // Carol, not in the team, gets nothing, even asking Alice directly.
    assert!(carol.teams.fetch_blob(carol.ep(), &sha).await.is_err());
    let req = Request {
        kind: crate::Kind::Blob,
        blob: Some(sha.clone()),
        ..Request::empty(&t)
    };
    let err = carol
        .teams
        .ask(carol.ep(), &alice.ep().addr(), &req)
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("not a member"), "{err:#}");
    let req = Request {
        kind: crate::Kind::Library,
        ..Request::empty(&t)
    };
    assert!(
        carol
            .teams
            .ask(carol.ep(), &alice.ep().addr(), &req)
            .await
            .is_err()
    );

    // A version edited after signing is dropped.
    let state = bob.teams.load(&t).unwrap().log.state();
    let mut forged = m.clone();
    forged.title = "Hacked".into();
    forged.created_at = "2099-01-01T00:00:00Z".into();
    assert_eq!(
        bob.teams
            .lib_apply(&t, &state, vec![forged], vec![])
            .unwrap(),
        0
    );

    // Alice removes the collection; the removal reaches Bob, and an old copy can't bring it back.
    {
        let mut lib = alice.teams.library().unwrap();
        cs_library::build::remove(&mut lib, "payments").unwrap();
    }
    let r = bob
        .teams
        .sync_with(bob.ep(), &t, alice.teams.id())
        .await
        .unwrap();
    assert_eq!(r.collections, 1);
    let lib = bob.teams.library().unwrap();
    assert!(lib.store.manifest("payments").unwrap().is_none());
    assert_eq!(bob.teams.lib_apply(&t, &state, vec![m], vec![]).unwrap(), 0);
}

/// Until someone chooses to share, joining a team and syncing sends none of what
/// they learned, old or new.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_shared_until_chosen() {
    let (alice, bob) = (dev("alice").await, dev("bob").await);
    let learn = |d: &Dev, text: &str| {
        let e = Episode::new("me", Space::Private, Kind::Worked, Some("shop".into()), text);
        d.ledger().insert(&e, Origin::Local, None).unwrap();
    };
    learn(&alice, "old, from before the team");
    learn(&bob, "bob's old one");
    let t = alice.teams.create("Shop", "Alice").unwrap().id;
    bob.teams.join(bob.ep(), &alice.invite(&t, Role::Member), "Bob").await.unwrap();
    learn(&alice, "new");
    alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    assert!(alice.team_learnings().is_empty() && bob.team_learnings().is_empty());

    // Listing changes nothing; sharing is a choice, and only for whoever makes it.
    assert_eq!(alice.teams.shareable(&t).unwrap().share.len(), 2);
    alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    assert!(bob.team_learnings().is_empty());
    assert_eq!(alice.teams.share(&t).unwrap(), 2);
    alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    let got: Vec<_> = bob.team_learnings().into_iter().map(|(_, t)| t).collect();
    assert_eq!(got, ["new", "old, from before the team"]);
}

/// With automatic sharing on, what is learned on projects reaches the team, old
/// and new; personal tasks don't. Someone in two teams shares with each what its members work on.
#[tokio::test(flavor = "multi_thread")]
async fn projects_sync_by_themselves_when_turned_on() {
    let (alice, bob) = (dev("alice").await, dev("bob").await);
    for d in [&alice, &bob] {
        d.teams.sharing.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let works_on = |d: &Dev, folder: &str, url: &str| {
        let dir = d.dir.join(folder);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/config"), format!("[remote \"origin\"]\n\turl = {url}\n")).unwrap();
        cs_memory::projects::saw(&d.ledger(), &dir).unwrap();
    };
    let learn = |d: &Dev, project: &str, text: &str| {
        let e = Episode::new("me", Space::Private, Kind::Worked, Some(project.into()), text);
        d.ledger().insert(&e, Origin::Local, None).unwrap();
    };
    let texts = |d: &Dev| d.team_learnings().into_iter().map(|(_, t)| t).collect::<Vec<_>>();
    works_on(&alice, "shop-fix", "git@github.com:acme/shop.git");
    works_on(&alice, "side", "git@github.com:alice/side.git");
    works_on(&bob, "store", "https://github.com/acme/shop");
    learn(&alice, "shop-fix", "a1 cargo test");
    learn(&alice, "shop-fix", "User guidance: a2 short commits");
    learn(&alice, "3512ff18a1bd65d2a77efcb8", "a personal task");
    learn(&bob, "store", "b1 npm test");

    let t = alice.teams.create("Shop", "Alice").unwrap().id;
    bob.teams.join(bob.ep(), &alice.invite(&t, Role::Member), "Bob").await.unwrap();
    alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    let mut all = vec!["User guidance: a2 short commits", "a1 cargo test", "b1 npm test"];
    assert_eq!(texts(&alice), all);
    assert_eq!(texts(&bob), all);
    // Under Bob's own folder name too.
    let recalled = bob.ledger().recent_for_project("store", 10).unwrap();
    assert!(recalled.iter().any(|e| e.text.starts_with("a1")));

    // What is learned later goes with the next sync, once; so does a project
    // only Alice works on.
    learn(&alice, "side", "a3 side project");
    for _ in 0..2 {
        alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    }
    all.insert(2, "a3 side project");
    assert_eq!(texts(&bob), all);

    // In a second team, each gets only what its members work on.
    alice.teams.create("Other", "Alice").unwrap();
    learn(&alice, "shop-fix", "a4 shop");
    learn(&alice, "side", "a5 side");
    alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    assert!(texts(&bob).contains(&"a4 shop".to_string()) && !texts(&bob).contains(&"a5 side".to_string()));

    // Teammates see codes, not the names of what others work on.
    let file = std::fs::read_to_string(bob.teams.path(&t).unwrap()).unwrap();
    assert!(!file.contains("alice/side"));
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_learnings_leave_the_team() {
    let (alice, bob, carol) = (dev("alice").await, dev("bob").await, dev("carol").await);
    let a = alice.learn(Space::Team, "alice: deploy with wrangler");
    let t = alice.teams.create("Payments", "Alice").unwrap().id;
    bob.teams.join(bob.ep(), &alice.invite(&t, Role::Member), "Bob").await.unwrap();
    let b = bob.learn(Space::Team, "bob: tests need --release");
    let c = carol.learn(Space::Team, "carol: use nextest");
    carol.teams.join(carol.ep(), &alice.invite(&t, Role::Member), "Carol").await.unwrap();
    for (from, to) in [(&bob, &alice), (&carol, &alice), (&bob, &alice)] {
        from.teams.sync_with(from.ep(), &t, to.teams.id()).await.unwrap();
    }
    for d in [&alice, &bob, &carol] {
        assert_eq!(d.team_learnings().len(), 3);
    }
    let has = |d: &Dev, e: &Episode| d.ledger().get(&e.uuid).unwrap().is_some();
    let delete = |d: &Dev, e: &Episode| cs_memory::forget::delete(&d.ledger(), &e.uuid).unwrap().1;

    // Bob deletes his own learning: it leaves Alice when they sync, and
    // Carol through Alice, without ever talking to Bob.
    assert_eq!(delete(&bob, &b), cs_memory::forget::Reach::Team { team: t.clone(), mine: true });
    bob.teams.sync_with(bob.ep(), &t, alice.teams.id()).await.unwrap();
    assert!(!has(&alice, &b));
    carol.teams.sync_with(carol.ep(), &t, alice.teams.id()).await.unwrap();
    assert!(!has(&carol, &b));
    // And nobody sends it back to Bob.
    bob.teams.sync_with(bob.ep(), &t, carol.teams.id()).await.unwrap();
    assert!(!has(&bob, &b));

    // Carol (a member) deletes Alice's learning: gone from Carol only, and
    // syncing doesn't bring it back.
    assert_eq!(delete(&carol, &a), cs_memory::forget::Reach::Team { team: t.clone(), mine: false });
    carol.teams.sync_with(carol.ep(), &t, alice.teams.id()).await.unwrap();
    bob.teams.sync_with(bob.ep(), &t, carol.teams.id()).await.unwrap();
    assert!(has(&alice, &a) && has(&bob, &a) && !has(&carol, &a));

    // Alice (an admin) deletes Carol's learning: it leaves everyone, Carol too.
    delete(&alice, &c);
    alice.teams.sync_with(alice.ep(), &t, bob.teams.id()).await.unwrap();
    assert!(!has(&bob, &c));
    carol.teams.sync_with(carol.ep(), &t, bob.teams.id()).await.unwrap();
    assert!(!has(&carol, &c));
    alice.teams.sync_with(alice.ep(), &t, carol.teams.id()).await.unwrap();
    assert!(!has(&alice, &c));
    assert_eq!(alice.team_learnings(), [pair("Alice", "alice: deploy with wrangler")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_cannot_delete_someone_elses_learning_for_the_team() {
    let (alice, bob) = (dev("alice").await, dev("bob").await);
    let a = alice.learn(Space::Team, "alice: deploy with wrangler");
    let t = alice.teams.create("Payments", "Alice").unwrap().id;
    bob.teams.join(bob.ep(), &alice.invite(&t, Role::Member), "Bob").await.unwrap();
    // Bob forges a team deletion of Alice's learning, signed with his own key.
    let at = log::now();
    let forged = Deletion {
        sig: log::sign(&bob.teams.key, &Deletion::signed_bytes(&t, &a.uuid, &at)),
        uuid: a.uuid.clone(),
        team: t.clone(),
        at,
        by: bob.teams.id().to_string(),
    };
    cs_memory::forget::apply(&bob.ledger(), &forged).unwrap();
    bob.teams.sync_with(bob.ep(), &t, alice.teams.id()).await.unwrap();
    assert!(alice.ledger().get(&a.uuid).unwrap().is_some());
}
