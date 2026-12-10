//! A tab running another coding agent over ACP, end to end through the
//! Manager. The agent is a stand-in: this test binary run again with
//! `CS_FAKE_ACP_AGENT=1` (the test harness's own lines on stdout aren't JSON,
//! so the client ignores them).

use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;

/// The stand-in agent: answers the handshake, streams a reply, asks to
/// write a file, writes and reads it back through the client, and reports
/// what it was given (MCP servers, the intro note).
#[test]
fn fake_acp_agent() {
    if std::env::var("CS_FAKE_ACP_AGENT").is_err() {
        return; // only when run as the agent
    }
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines().map_while(Result::ok);
    let mut out = std::io::stdout();
    let mut send = |v: Value| {
        writeln!(out, "{v}").unwrap();
        out.flush().unwrap();
    };
    let mut next = || -> Option<Value> { lines.next().and_then(|l| serde_json::from_str(&l).ok()) };
    let mut mcp = Vec::new();
    let mut cwd = String::new();
    let update = |u: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s-1", "update": u}});
    while let Some(msg) = next() {
        let id = msg["id"].clone();
        match msg["method"].as_str() {
            Some("initialize") => send(json!({"jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": 1, "agentCapabilities": {"loadSession": true}}})),
            Some("session/new") | Some("session/load") => {
                mcp = msg["params"]["mcpServers"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                cwd = msg["params"]["cwd"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                if msg["method"] == "session/load" {
                    send(update(
                        json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "earlier question"}}),
                    ));
                    send(update(
                        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "earlier answer"}}),
                    ));
                    send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
                } else {
                    send(json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": "s-1"}}));
                }
            }
            Some("session/prompt") => {
                let blocks = msg["params"]["prompt"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let text = blocks
                    .last()
                    .and_then(|b| b["text"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let names: Vec<&str> = mcp.iter().filter_map(|m| m["name"].as_str()).collect();
                let first = blocks
                    .first()
                    .and_then(|b| b["text"].as_str())
                    .unwrap_or_default();
                let first = first.lines().next().unwrap_or_default().to_string();
                if text == "install" {
                    // A command that fails, then a variant that works: a lesson.
                    for (tid, cmd, status, out) in [
                        (
                            "t5",
                            "npm ci",
                            "failed",
                            "npm ERR! ETIMEDOUT registry.npmjs.org",
                        ),
                        ("t6", "npm ci --offline", "completed", "added 12 packages"),
                    ] {
                        send(update(
                            json!({"sessionUpdate": "tool_call", "toolCallId": tid, "title": format!("Run {cmd}"),
                            "kind": "execute", "status": status, "rawInput": {"command": cmd},
                            "content": [{"type": "content", "content": {"type": "text", "text": out}}]}),
                        ));
                    }
                    send(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}));
                    continue;
                }
                if let Some(target) = text.strip_prefix("escape ") {
                    // Write outside the project: directly, then through the client.
                    let direct = std::fs::write(format!("{target}/direct.txt"), "x").is_ok();
                    send(
                        json!({"jsonrpc": "2.0", "id": 103, "method": "fs/write_text_file",
                        "params": {"sessionId": "s-1", "path": format!("{target}/via-client.txt"), "content": "x"}}),
                    );
                    let via = next().unwrap();
                    let via_ok = via.get("error").is_none();
                    send(update(
                        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text",
                        "text": format!("direct: {}, via client: {}", if direct { "written" } else { "blocked" },
                            if via_ok { "written" } else { "refused" })}}),
                    ));
                    send(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}));
                    continue;
                }
                if text == "report" {
                    send(update(
                        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text",
                        "text": format!("Blocks: {}. First: {first}", blocks.len())}}),
                    ));
                    send(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}));
                    continue;
                }
                send(update(
                    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text",
                    "text": format!("On it: {text}. MCP: {}. Blocks: {}. First: {first}.", names.join(","), blocks.len())}}),
                ));
                send(update(
                    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": " Writing now."}}),
                ));
                send(update(
                    json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Write hello.txt",
                    "kind": "edit", "status": "pending", "rawInput": {"path": "hello.txt"}}),
                ));
                send(
                    json!({"jsonrpc": "2.0", "id": 100, "method": "session/request_permission", "params": {
                    "sessionId": "s-1",
                    "toolCall": {"toolCallId": "t1", "title": "Write hello.txt", "kind": "edit", "rawInput": {"path": "hello.txt"}},
                    "options": [
                        {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}}),
                );
                // Wait for the answer (a session/cancel may come first).
                let answer = loop {
                    let m = next().expect("client went away");
                    if m["id"] == 100 {
                        break m;
                    }
                };
                if answer["result"]["outcome"]["optionId"] == "yes" {
                    let path = format!("{cwd}/hello.txt");
                    send(
                        json!({"jsonrpc": "2.0", "id": 101, "method": "fs/write_text_file",
                        "params": {"sessionId": "s-1", "path": path, "content": "hi there"}}),
                    );
                    let _ = next();
                    send(
                        json!({"jsonrpc": "2.0", "id": 102, "method": "fs/read_text_file",
                        "params": {"sessionId": "s-1", "path": path}}),
                    );
                    let read = next().unwrap();
                    send(update(
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                        "content": [{"type": "content", "content": {"type": "text",
                            "text": format!("read back: {}", read["result"]["content"].as_str().unwrap_or("?"))}}]}),
                    ));
                    send(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}));
                } else {
                    send(update(
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed",
                        "content": [{"type": "content", "content": {"type": "text", "text": "not allowed"}}]}),
                    ));
                    let reason = if answer["result"]["outcome"]["outcome"] == "cancelled" {
                        "cancelled"
                    } else {
                        "end_turn"
                    };
                    send(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": reason}}));
                }
            }
            _ => {}
        }
    }
    std::process::exit(0);
}

fn fake_engine() -> engines::Engine {
    engines::Engine {
        id: "fake".into(),
        label: "Fake agent".into(),
        // The variable goes to the child only, never to this test process.
        acp: [
            if cfg!(windows) {
                // cmd's `set X=1&& program` sets it for that program only.
                vec!["cmd".into(), "/c".into(), "set".into(), "CS_FAKE_ACP_AGENT=1&&".into()]
            } else {
                vec!["/usr/bin/env".into(), "CS_FAKE_ACP_AGENT=1".into()]
            },
            vec![std::env::current_exe().unwrap().display().to_string()],
        ]
        .concat()
        .into_iter()
        .chain([
            "--exact".into(),
            "acp_tests::fake_acp_agent".into(),
            "--nocapture".into(),
            "--quiet".into(),
        ])
        .collect(),
        pty: Vec::new(),
        instructions: None,
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn texts(m: &Manager, id: &str) -> Vec<ChatItem> {
    m.chat_log(id).unwrap()
}

#[test]
fn another_agent_runs_in_a_chat_tab() {
    let state = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let events: Arc<Mutex<Vec<SessionEvent>>> = Arc::default();
    let sink: Sink = {
        let e = events.clone();
        Arc::new(move |ev| e.lock().unwrap().push(ev))
    };
    let m = trusting(Manager::open(state.path().into(), sink).unwrap());
    let mut settings = m.settings();
    settings.mode = Mode::Chat;
    settings.engines = vec![fake_engine()];
    m.set_settings(settings).unwrap();
    m.set_agent(Some(AgentSetup {
        args: Vec::new(),
        note: "MEMORY RULE".into(),
        on_close: None,
        mcp: vec![acp::McpServer {
            name: "commonshell".into(),
            command: "/bin/cs".into(),
            args: vec!["mcp".into()],
        }],
        recall: Some(Arc::new(|_cwd, task| Some(format!("RECALL for {task}")))),
    }));
    assert!(m.engines().iter().any(|e| e.id == "fake" && e.installed));
    assert!(m.create_engine(None, "nope").is_err());

    let info = m
        .create_engine(Some(work.path().display().to_string()), "fake")
        .unwrap();
    let id = info.id.clone();
    assert_eq!(info.engine.as_deref(), Some("fake"));
    wait_for("the handshake", || {
        m.info(&id).unwrap().status == Status::Ready
    });

    // A message streams a reply, with the MCP server and the note given.
    m.send(&id, "make a file").unwrap();
    wait_for("the permission card", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Permission { decision: None, .. }))
    });
    assert_eq!(m.info(&id).unwrap().status, Status::Waiting);
    let log = texts(&m, &id);
    let reply = log.iter().find_map(|i| match i {
        ChatItem::Text { text } => Some(text.clone()),
        _ => None,
    });
    assert_eq!(
        reply.as_deref(),
        Some("On it: make a file. MCP: commonshell. Blocks: 3. First: MEMORY RULE. Writing now."),
        "chunks join into one reply; the note, then recall, then the message: {log:?}"
    );
    assert!(
        log.iter()
            .any(|i| matches!(i, ChatItem::ToolUse { name, .. } if name == "Write hello.txt"))
    );

    // Allowed: the agent writes through Commonshell and reads it back.
    let rid = log
        .iter()
        .find_map(|i| match i {
            ChatItem::Permission { request_id, .. } => Some(request_id.clone()),
            _ => None,
        })
        .unwrap();
    m.respond(&id, &rid, Decision::Allow).unwrap();
    wait_for("the turn to end", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Done { .. }))
    });
    assert_eq!(
        std::fs::read_to_string(work.path().join("hello.txt")).unwrap(),
        "hi there"
    );
    let log = texts(&m, &id);
    assert!(log.iter().any(|i| matches!(i, ChatItem::ToolResult { content, is_error: false, .. } if content == "read back: hi there")));
    assert!(log.iter().any(|i| matches!(
        i,
        ChatItem::Done {
            is_error: false,
            ..
        }
    )));
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, SessionEvent::Files { .. }))
    );
    wait_for("ready again", || {
        m.info(&id).unwrap().status == Status::Ready
    });

    // Denied: the tool call fails, and the note isn't sent twice.
    m.send(&id, "again").unwrap();
    wait_for("the second card", || {
        texts(&m, &id)
            .iter()
            .filter(|i| matches!(i, ChatItem::Permission { .. }))
            .count()
            == 2
    });
    let log = texts(&m, &id);
    assert!(
        log.iter()
            .any(|i| matches!(i, ChatItem::Text { text } if text.contains("Blocks: 1.")))
    );
    let rid = log
        .iter()
        .rev()
        .find_map(|i| match i {
            ChatItem::Permission { request_id, .. } => Some(request_id.clone()),
            _ => None,
        })
        .unwrap();
    m.respond(&id, &rid, Decision::Deny).unwrap();
    wait_for("the failed tool", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::ToolResult { is_error: true, .. }))
    });

    // A failed command then a working variant is noticed, shown, and
    // offered to the agent with the next message (once).
    m.send(&id, "install").unwrap();
    wait_for("the lesson", || {
        texts(&m, &id).iter().any(|i| matches!(i, ChatItem::Notice { text } if text.starts_with("Commonshell noticed: `npm ci` failed")))
    });
    wait_for("ready", || m.info(&id).unwrap().status == Status::Ready);
    m.send(&id, "report").unwrap();
    wait_for("the report", || {
        texts(&m, &id).iter().any(|i| matches!(i, ChatItem::Text { text } if text == "Blocks: 2. First: Commonshell noticed in your last turn:"))
    });
    wait_for("ready", || m.info(&id).unwrap().status == Status::Ready);
    m.send(&id, "report").unwrap();
    wait_for("the plain report", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Text { text } if text == "Blocks: 1. First: report"))
    });
    wait_for("ready", || m.info(&id).unwrap().status == Status::Ready);

    // Restarting loads the same conversation (the agent replays it).
    m.restart(&id).unwrap();
    wait_for("reloaded", || {
        m.info(&id).unwrap().status == Status::Ready
            && texts(&m, &id)
                .iter()
                .any(|i| matches!(i, ChatItem::Text { text } if text == "earlier answer"))
    });
    assert!(
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::User { text } if text == "earlier question"))
    );

    // A stop while it waits on a question answers it "cancelled".
    m.send(&id, "one more").unwrap();
    wait_for("the third card", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Permission { decision: None, .. }))
    });
    m.interrupt(&id).unwrap();
    wait_for("stopped", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Done { result: Some(r), .. } if r == "Stopped."))
    });

    // The engine and its session survive a restart of the app.
    m.shutdown();
    drop(m);
    let m2 = trusting(Manager::open(state.path().into(), Arc::new(|_| {})).unwrap());
    let back = m2.list().into_iter().find(|s| s.id == id).unwrap();
    assert_eq!(back.engine.as_deref(), Some("fake"));
    assert_eq!(
        m2.lock().get(&id).unwrap().info.engine_session.as_deref(),
        Some("s-1")
    );
    // Closed, it stays in the history (it has a conversation to resume),
    // marked with its agent, though Claude Code has no transcript of it.
    m2.close(&id).unwrap();
    let row = m2.history().into_iter().find(|e| e.id == id).expect("listed after closing");
    assert!(!row.open);
    assert_eq!(row.engine.as_deref(), Some("fake"));
    assert!(row.last_active.is_some());
    m2.shutdown();
}

#[test]
fn a_missing_agent_says_so_in_the_tab() {
    let state = tempfile::tempdir().unwrap();
    let m = trusting(Manager::open(state.path().into(), Arc::new(|_| {})).unwrap());
    let mut settings = m.settings();
    settings.mode = Mode::Chat;
    settings.allow_home = true; // the tab opens in home (no folder given)
    settings.engines = vec![engines::Engine {
        id: "ghost".into(),
        label: "Ghost".into(),
        acp: vec!["definitely-not-installed-agent".into()],
        pty: Vec::new(),
        instructions: None,
    }];
    m.set_settings(settings).unwrap();
    let info = m.create_engine(None, "ghost").unwrap();
    assert_eq!(info.status, Status::Exited);
    let log = m.chat_log(&info.id).unwrap();
    assert!(
        matches!(log.last(), Some(ChatItem::Notice { text }) if text.contains("Ghost is not installed")),
        "{log:?}"
    );
    m.shutdown();
}

#[test]
fn graded_permissions_shadow_then_balanced() {
    let state = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    std::fs::create_dir(work.path().join(".git")).unwrap(); // edits here can be undone
    let m = trusting(Manager::open(state.path().into(), Arc::new(|_| {})).unwrap());
    let mut settings = m.settings();
    settings.mode = Mode::Chat;
    settings.engines = vec![fake_engine()];
    assert_eq!(settings.permissions, grade::Mode::Balanced, "new settings start on Balanced");
    settings.permissions = grade::Mode::Shadow;
    m.set_settings(settings.clone()).unwrap();
    let id = m
        .create_engine(Some(work.path().display().to_string()), "fake")
        .unwrap()
        .id;
    wait_for("ready", || m.info(&id).unwrap().status == Status::Ready);

    // Shadow: the person is still asked; the log says what the grader would do.
    m.send(&id, "make a file").unwrap();
    wait_for("a card", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Permission { decision: None, .. }))
    });
    let rid = texts(&m, &id)
        .iter()
        .find_map(|i| match i {
            ChatItem::Permission { request_id, .. } => Some(request_id.clone()),
            _ => None,
        })
        .unwrap();
    m.respond(&id, &rid, Decision::Allow).unwrap();
    wait_for("done", || {
        m.info(&id).unwrap().status == Status::Ready
            && texts(&m, &id)
                .iter()
                .any(|i| matches!(i, ChatItem::Done { .. }))
    });
    let p = m.permissions(Some(&work.path().display().to_string()));
    let last = &p["recent"][0];
    assert_eq!(
        (
            last["grade"].as_str(),
            last["would"].as_str(),
            last["answer"].as_str()
        ),
        (Some("G1"), Some("allow"), Some("allow")),
        "{p}"
    );
    assert_eq!(p["stats"]["G1"]["would_save"], 1);

    // Balanced: an in-project edit in a git tree is allowed without a card.
    settings.permissions = grade::Mode::Balanced;
    m.set_settings(settings).unwrap();
    std::fs::remove_file(work.path().join("hello.txt")).unwrap();
    m.send(&id, "again").unwrap();
    wait_for("the turn", || {
        texts(&m, &id)
            .iter()
            .filter(|i| matches!(i, ChatItem::Done { .. }))
            .count()
            == 2
    });
    let log = texts(&m, &id);
    assert!(
        log.iter().any(|i| matches!(i, ChatItem::Notice { text } if text.starts_with("Allowed Write hello.txt (G1: edits a file in the project"))),
        "{log:?}"
    );
    assert_eq!(
        log.iter()
            .filter(|i| matches!(
                i,
                ChatItem::Permission {
                    decision: Some(Decision::Allow),
                    ..
                }
            ))
            .count(),
        2
    );
    assert!(
        !log.iter()
            .any(|i| matches!(i, ChatItem::Permission { decision: None, .. }))
    );
    assert_eq!(
        std::fs::read_to_string(work.path().join("hello.txt")).unwrap(),
        "hi there"
    );
    assert_eq!(m.permissions(None)["stats"]["G1"]["auto_allowed"], 1);
    m.shutdown();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn autonomous_mode_sandboxes_the_agent() {
    if !sandbox::available() {
        return;
    }
    let state = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    std::fs::create_dir(work.path().join(".git")).unwrap();
    // Outside the project and outside the temp folders the sandbox allows.
    let outside = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let m = trusting(Manager::open(state.path().into(), Arc::new(|_| {})).unwrap());
    let mut settings = m.settings();
    settings.mode = Mode::Chat;
    settings.engines = vec![fake_engine()];
    settings.permissions = grade::Mode::Autonomous;
    m.set_settings(settings).unwrap();
    let id = m
        .create_engine(Some(work.path().display().to_string()), "fake")
        .unwrap()
        .id;
    wait_for("ready", || m.info(&id).unwrap().status == Status::Ready);

    // Work inside the project goes ahead (an edit is G1).
    m.send(&id, "make a file").unwrap();
    wait_for("done", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Done { .. }))
    });
    assert_eq!(
        std::fs::read_to_string(work.path().join("hello.txt")).unwrap(),
        "hi there"
    );
    wait_for("ready", || m.info(&id).unwrap().status == Status::Ready);

    // Writes outside it fail both ways.
    m.send(&id, &format!("escape {}", outside.path().display()))
        .unwrap();
    wait_for("the escape report", || {
        texts(&m, &id)
            .iter()
            .any(|i| matches!(i, ChatItem::Text { text } if text.starts_with("direct:")))
    });
    let report = texts(&m, &id)
        .iter()
        .find_map(|i| match i {
            ChatItem::Text { text } if text.starts_with("direct:") => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(report, "direct: blocked, via client: refused");
    assert!(
        !outside.path().join("direct.txt").exists()
            && !outside.path().join("via-client.txt").exists()
    );
    m.shutdown();
}
