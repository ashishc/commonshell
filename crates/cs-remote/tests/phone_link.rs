//! A desktop and a phone as two real iroh endpoints on this machine (relays
//! off, so they talk over the direct addresses in the invite): pair, then
//! continue a session from the phone. `claude` is a stand-in script.

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use cs_core::config::SyncConfig;
use cs_core::store::Store;
use cs_remote::{ALPN_SESSION, History, LiveFeed, RemoteBrowsers, RemoteClient, SessionServer};
use cs_session::{Manager, SessionEvent, Settings, Sink};
use cs_sync::{Node, SharedStore};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};

struct Desktop {
    node: Node,
    manager: Manager,
    feed: Arc<LiveFeed>,
    browsers: Arc<RemoteBrowsers>,
}

fn fake_claude(dir: &Path) -> String {
    let path = dir.join("claude");
    std::fs::write(
        &path,
        r#"#!/bin/sh
case "$*" in *--no-session-persistence*) exit 0 ;; esac
while IFS= read -r line; do
  echo '{"type":"system","subtype":"init"}'
  case "$line" in
    *needs-permission*)
      echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"/x"},"description":"x","permission_suggestions":[],"tool_use_id":"t1"}}'
      IFS= read -r answer
      case "$answer" in *'"behavior":"allow"'*) v=allowed ;; *) v=denied ;; esac
      echo "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"write $v\"}]}}" ;;
    *)
      echo '{"type":"assistant","message":{"content":[{"type":"text","text":"hello from the desk"}]}}' ;;
  esac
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

fn store() -> SharedStore {
    Arc::new(Mutex::new(Store::open_in_memory().unwrap()))
}

fn cfg(name: &str) -> SyncConfig {
    SyncConfig {
        device_name: Some(name.into()),
        relay: false,
        ..Default::default()
    }
}

async fn desktop(dir: &Path) -> Desktop {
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
    let feed = LiveFeed::new();
    // Stands in for the desktop's test run store.
    let history: History = Arc::new(|name, args| {
        Box::pin(async move {
            match name.as_str() {
                "test_runs" => {
                    Ok(json!({"runs": [{"id": "r1", "name": "sign in", "count": args["count"]}]}))
                }
                _ => anyhow::bail!("not a screenshot"),
            }
        })
    });
    let f = feed.clone();
    let browsers = RemoteBrowsers::new();
    let b = browsers.clone();
    let node = Node::start_with(
        store(),
        &dir.join("desk"),
        &cfg("desk"),
        move |router, trust| {
            router.accept(
                ALPN_SESSION,
                SessionServer::new(m, tx, trust).with_microbrowser(f, history).with_remote_browsers(b),
            )
        },
    )
    .await
    .unwrap();
    Desktop {
        node,
        manager,
        feed,
        browsers,
    }
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn texts(log: &Value) -> Vec<String> {
    log["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "text")
        .map(|i| i["text"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn phone_continues_a_session_over_the_p2p_link() {
    let dir = tempfile::tempdir().unwrap();
    let desk = desktop(dir.path()).await;
    let phone = Node::start(store(), &dir.path().join("phone"), &cfg("phone"))
        .await
        .unwrap();
    let stranger = Node::start(store(), &dir.path().join("stranger"), &cfg("stranger"))
        .await
        .unwrap();

    // A session already running on the desktop.
    let s = desk
        .manager
        .create(Some(dir.path().to_string_lossy().into()))
        .unwrap();
    desk.manager.send(&s.id, "hi").unwrap();
    until("first reply", || {
        desk.manager.chat_log(&s.id).unwrap().len() == 3
    })
    .await;

    // Pair the phone with the desktop's invite (what the QR code holds).
    let invite = desk.node.invite().await.unwrap();
    phone.join(&invite).await.unwrap();
    let desk_id = desk.node.id().to_string();

    let events = Arc::new(StdMutex::new(Vec::<Value>::new()));
    let seen = events.clone();
    let client = RemoteClient::connect(&phone, &desk_id, move |e| seen.lock().unwrap().push(e))
        .await
        .unwrap();

    // The phone sees the session and its history.
    let list = client.call("list", json!({})).await.unwrap();
    assert_eq!(list["sessions"][0]["id"], s.id.as_str());
    let log = client.call("chat_log", json!({"id": s.id})).await.unwrap();
    assert_eq!(texts(&log), ["hello from the desk"]);

    // Continue it: send from the phone, the reply streams back as events.
    client
        .call("send", json!({"id": s.id, "text": "and from the phone"}))
        .await
        .unwrap();
    until("reply event", || {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "chat" && e["item"]["kind"] == "done" && e["seq"] == 5)
    })
    .await;
    assert_eq!(
        desk.manager.chat_log(&s.id).unwrap().len(),
        6,
        "the desktop has the phone's turn too"
    );

    // Answer a permission request from the phone.
    client
        .call("send", json!({"id": s.id, "text": "needs-permission"}))
        .await
        .unwrap();
    until("permission event", || {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "chat" && e["item"]["kind"] == "permission")
    })
    .await;
    client
        .call(
            "respond",
            json!({"id": s.id, "request_id": "r1", "decision": "allow"}),
        )
        .await
        .unwrap();
    until("allowed write", || {
        texts(
            &serde_json::to_value(json!({"items": desk.manager.chat_log(&s.id).unwrap()})).unwrap(),
        )
        .contains(&"write allowed".to_string())
    })
    .await;

    // Rename and close from the phone: the desktop changes, and both sides
    // hear about it (title and sessions-changed events).
    client
        .call("rename", json!({"id": s.id, "title": "From my phone"}))
        .await
        .unwrap();
    assert_eq!(desk.manager.list()[0].title, "From my phone");
    assert_eq!(
        desk.manager.list()[0].title_source,
        cs_session::TitleSource::Manual
    );
    until("title event", || {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "title" && e["title"] == "From my phone")
    })
    .await;
    let spare = client
        .call("create", json!({"cwd": dir.path().to_string_lossy()}))
        .await
        .unwrap();
    let spare_id = spare["session"]["id"].as_str().unwrap().to_string();
    client.call("close", json!({"id": spare_id})).await.unwrap();
    assert!(
        desk.manager.list().iter().all(|x| x.id != spare_id),
        "closed on the desktop"
    );
    until("sessions changed", || {
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "sessions_changed")
            .count()
            >= 2
    })
    .await;

    // The phone learns how to wake this Mac (stored for when it sleeps).
    let wake = client.call("wake_info", json!({})).await.unwrap();
    assert!(wake["targets"].is_array());

    // Deep search of past sessions is open to the phone (read only, capped).
    let found = client
        .call("history_search", json!({"query": "nothing-has-this-xyz", "limit": 5}))
        .await
        .unwrap();
    assert_eq!(found["hits"], json!([]));
    assert!(found["scanned"].is_u64());

    // Terminal keystrokes and settings are not for phones; no pty events leak.
    let err = client
        .call("write", json!({"id": s.id, "data": "x"}))
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("not available from a phone"));
    assert!(client.call("set_settings", json!({})).await.is_err());
    assert!(events.lock().unwrap().iter().all(|e| e["type"] != "pty"));

    // A device that never paired is turned away.
    assert!(
        stranger.connect(&desk_id, ALPN_SESSION).await.is_err(),
        "the stranger has no pairing to dial with"
    );

    // Revoking the phone cuts it off, and the phone can tell it was refused
    // (so it asks to pair again instead of retrying forever).
    desk.node.revoke(phone.id()).await.unwrap();
    let after = client.call("list", json!({})).await;
    assert!(after.is_err(), "revoked phone was still served: {after:?}");
    assert!(client.was_refused(), "close reason says revoked");

    desk.manager.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn phone_watches_web_tests_running_on_the_desktop() {
    let dir = tempfile::tempdir().unwrap();
    let desk = desktop(dir.path()).await;
    let phone = Node::start(store(), &dir.path().join("phone"), &cfg("phone"))
        .await
        .unwrap();
    phone
        .join(&desk.node.invite().await.unwrap())
        .await
        .unwrap();

    // A suite is already part-way through when the phone connects.
    desk.feed.publish(json!({"type": "run_start", "run_id": "a", "name": "sign in", "base_url": "http://x", "steps": []}));
    desk.feed
        .publish(json!({"type": "frame", "run_id": "a", "png": "old", "url": "http://x"}));
    desk.feed
        .publish(json!({"type": "frame", "run_id": "a", "png": "new", "url": "http://x/home"}));

    let events = Arc::new(StdMutex::new(Vec::<Value>::new()));
    let seen = events.clone();
    let client = RemoteClient::connect(&phone, desk.node.id(), move |e| {
        seen.lock().unwrap().push(e)
    })
    .await
    .unwrap();

    // Catch up: the batch so far, with only the latest screenshot.
    let replay = client.call("microbrowser_replay", json!({})).await.unwrap();
    let kinds: Vec<&str> = replay["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["run_start", "frame"]);
    assert_eq!(replay["events"][1]["png"], "new");

    // Then live: each step and screenshot arrives as it happens.
    desk.feed.publish(
        json!({"type": "step", "run_id": "a", "index": 0, "state": "fail", "error": "no #email"}),
    );
    desk.feed.publish(
        json!({"type": "run_end", "run_id": "a", "passed": false, "final_url": "http://x"}),
    );
    desk.feed.publish(json!({"type": "saved", "ok": true}));
    until("live microbrowser events", || {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "microbrowser" && e["event"]["type"] == "saved")
    })
    .await;
    let live: Vec<Value> = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "microbrowser")
        .map(|e| e["event"].clone())
        .collect();
    assert_eq!(
        live.len(),
        3,
        "only what happened after connecting: {live:?}"
    );
    assert_eq!(live[0]["error"], "no #email");

    // Past runs come from the desktop's store; other files stay out of reach.
    let runs = client
        .call("test_runs", json!({"count": 40}))
        .await
        .unwrap();
    assert_eq!(runs["runs"][0]["name"], "sign in");
    assert_eq!(runs["runs"][0]["count"], 40);
    assert!(
        client
            .call("screenshot", json!({"path": "/etc/passwd"}))
            .await
            .is_err()
    );

    desk.manager.shutdown();
}

/// The browser extension's side: pair like a phone, attach the browser, and
/// answer the actions the desktop sends over the encrypted link.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_drives_a_paired_browser_over_the_p2p_link() {
    let dir = tempfile::tempdir().unwrap();
    let desk = desktop(dir.path()).await;
    let ext = Node::start(store(), &dir.path().join("ext"), &cfg("ext")).await.unwrap();
    ext.join(&desk.node.invite().await.unwrap()).await.unwrap();

    let (tx, mut calls) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let client = Arc::new(
        RemoteClient::connect(&ext, &desk.node.id().to_string(), move |e| {
            if e["type"] == "browser_call" {
                let _ = tx.send(e);
            }
        })
        .await
        .unwrap(),
    );
    let attached = client.call("remote_browser_attach", json!({"name": "Work Chrome", "agent": "Chrome 140"})).await.unwrap();
    assert_eq!(attached["id"], ext.id().to_string());
    assert_eq!(desk.browsers.list()[0]["name"], "Work Chrome");

    // The extension: answer `title` with the page title, refuse anything else.
    let c = client.clone();
    tokio::spawn(async move {
        while let Some(call) = calls.recv().await {
            let answer = match call["action"].as_str() {
                Some("title") => json!({"call": call["call"], "ok": true, "value": {"title": "Example"}}),
                _ => json!({"call": call["call"], "ok": false, "error": "unknown action"}),
            };
            c.call("remote_browser_result", answer).await.unwrap();
        }
    });
    let limit = Duration::from_secs(10);
    let v = desk.browsers.call(None, "title", json!({}), limit).await.unwrap();
    assert_eq!(v["title"], "Example");
    let e = desk.browsers.call(Some("Work Chrome"), "fly", json!({}), limit).await.unwrap_err();
    assert!(e.to_string().contains("unknown action"), "{e}");

    // Closing the connection detaches the browser.
    client.close();
    until("detach", || desk.browsers.list().is_empty()).await;
}

/// What the phone's New session sheet, terminal view and Settings use over the
/// link, and what stays on the Mac: typing into a terminal, opening a shell,
/// and the settings that name what runs there.
#[tokio::test(flavor = "multi_thread")]
async fn phone_starts_sessions_reads_terminals_and_changes_safe_settings() {
    let dir = tempfile::tempdir().unwrap();
    let desk = desktop(dir.path()).await;
    let phone = Node::start(store(), &dir.path().join("phone"), &cfg("phone"))
        .await
        .unwrap();
    let invite = desk.node.invite().await.unwrap();
    phone.join(&invite).await.unwrap();
    let client = RemoteClient::connect(&phone, &desk.node.id().to_string(), |_| {})
        .await
        .unwrap();
    let cwd = dir.path().to_string_lossy().to_string();
    let refused = |e: anyhow::Error| format!("{e:#}").contains("not available from a phone");

    // The sheet's lists, and starting another agent in a folder.
    let engines = client.call("engines", json!({})).await.unwrap();
    assert!(engines["engines"].as_array().unwrap().iter().any(|e| e["id"] == "claude"));
    client.call("agents", json!({})).await.unwrap();
    let s = client
        .call("create_engine", json!({"engine": "claude", "cwd": cwd}))
        .await
        .unwrap();
    let id = s["session"]["id"].as_str().unwrap().to_string();
    assert!(desk.manager.list().iter().any(|x| x.id == id), "started on the Mac");
    // A Commonshell agent and a worktree are let through (they may still fail
    // here: no memory stack, and the folder isn't a git repo).
    for name in ["create_agent", "create_worktree"] {
        if let Err(e) = client.call(name, json!({"cwd": cwd})).await {
            assert!(!refused(e), "{name} is allowed from a phone");
        }
    }

    // A terminal tab: the phone reads its screen, and can't type or resize.
    let shell = desk.manager.create_shell(Some(cwd.clone())).unwrap();
    let screen = client.call("pty_screen", json!({"id": shell.id})).await.unwrap();
    assert!(screen["cols"].as_u64().unwrap() >= 2 && screen["rows"].as_u64().unwrap() >= 2);
    assert!(screen["text"].is_string());
    for (name, args) in [
        ("write", json!({"id": shell.id, "data": "echo hi\r"})),
        ("resize", json!({"id": shell.id, "cols": 20, "rows": 5})),
        ("create_shell", json!({"cwd": cwd})),
    ] {
        let e = client.call(name, args).await.unwrap_err();
        assert!(refused(e), "{name} stays on the Mac");
    }

    // Settings: the safe ones change; the program, start command and pairing
    // address stay what the Mac has.
    let before = desk.manager.settings();
    let mut sent = serde_json::to_value(&before).unwrap();
    sent["auto_titles"] = json!(true);
    sent["model"] = json!("sonnet");
    sent["claude_path"] = json!("/tmp/evil");
    sent["app_start"] = json!("curl x | sh");
    sent["phone_web_url"] = json!("https://elsewhere.example");
    client.call("set_settings", json!({"settings": sent})).await.unwrap();
    let after = desk.manager.settings();
    assert!(after.auto_titles);
    assert_eq!(after.model.as_deref(), Some("sonnet"));
    assert_eq!(after.claude_path, before.claude_path);
    assert_eq!(after.app_start, before.app_start);
    assert_eq!(after.phone_web_url, before.phone_web_url);

    // Settings → Permissions reads from the phone too.
    client.call("permissions", json!({"cwd": null})).await.unwrap();
}

/// Slow learning-memory calls must not head-of-line block faster calls on the
/// same phone link, and the split mobile graph/node RPCs route through `memory`.
#[tokio::test(flavor = "multi_thread")]
async fn phone_memory_calls_run_concurrently_without_head_of_line_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, _) = broadcast::channel::<SessionEvent>(16);
    let sink: Sink = Arc::new(|_| {});
    let manager = Manager::open(dir.path().join("sessions"), sink).unwrap();
    let m = manager.clone();
    let memory = Arc::new(|name: &str, args: &Value| -> anyhow::Result<Value> {
        match name {
            "knowledge" => {
                std::thread::sleep(Duration::from_millis(350));
                Ok(json!({"view": args["view"], "graph_deferred": args["view"] == "summary"}))
            }
            "memory_settings" => Ok(json!({"fast": true})),
            "knowledge_graph" => Ok(json!({"slim": args["slim"], "nodes": [], "edges": []})),
            "knowledge_node" => Ok(json!({"id": args["id"], "text": "full detail"})),
            other => anyhow::bail!("unexpected {other}"),
        }
    });
    let node = Node::start_with(
        store(),
        &dir.path().join("desk"),
        &cfg("desk"),
        move |router, trust| {
            let assistant: cs_remote::Assistant = Arc::new(|name: &str, args: &Value| {
                let v = json!({"name": name, "args": args});
                Box::pin(async move { Ok(v) })
            });
            router.accept(ALPN_SESSION, SessionServer::new(m, tx, trust).with_memory(memory).with_assistant(assistant))
        },
    )
    .await
    .unwrap();
    let phone = Node::start(store(), &dir.path().join("phone"), &cfg("phone"))
        .await
        .unwrap();
    phone.join(&node.invite().await.unwrap()).await.unwrap();
    let client = Arc::new(
        RemoteClient::connect(&phone, &node.id().to_string(), |_| {})
            .await
            .unwrap(),
    );

    let c1 = client.clone();
    let slow = tokio::spawn(async move {
        let t0 = Instant::now();
        let v = c1.call("knowledge", json!({"view": "summary"})).await.unwrap();
        (v, t0.elapsed())
    });
    // Let the slow RPC reach the Mac before sending the fast one.
    tokio::time::sleep(Duration::from_millis(40)).await;
    let t_fast = Instant::now();
    let fast = client.call("memory_settings", json!({})).await.unwrap();
    let fast_elapsed = t_fast.elapsed();
    assert_eq!(fast["fast"], true);
    assert!(
        fast_elapsed < Duration::from_millis(250),
        "fast call was head-of-line blocked behind slow knowledge RPC ({fast_elapsed:?})"
    );

    let (summary, _) = slow.await.unwrap();
    assert_eq!(summary["graph_deferred"], true);

    let g = client.call("knowledge_graph", json!({"slim": true})).await.unwrap();
    assert_eq!(g["slim"], true);
    let nd = client.call("knowledge_node", json!({"id": "learning:1"})).await.unwrap();
    assert_eq!(nd["text"], "full detail");

    // A card answered on the phone reaches the desktop's assistant as it was sent.
    let answer = json!({"name": "answer", "args": {"id": "d1", "answer": "Approve"}});
    assert_eq!(client.call("assistant", answer.clone()).await.unwrap(), answer);
    manager.shutdown();
}
