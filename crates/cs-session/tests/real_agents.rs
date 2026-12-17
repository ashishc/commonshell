//! Chat mode against the real agents, through the Manager, as the chat view
//! sees it: a file write and a command that both need approval, answered
//! from the permission cards. Uses a little quota:
//! `cargo test -p cs-session --test real_agents -- --ignored --nocapture --test-threads=1`

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cs_session::{ChatItem, Decision, Manager, Mode, Settings, Sink, grade};

fn wait_until(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(300));
    }
}

/// Send the prompt, allow every question as it comes, and return the log once the turn ends.
fn run_turn(m: &Manager, id: &str) -> Vec<ChatItem> {
    wait_until("the agent to start", 120, || {
        m.list().iter().any(|s| s.id == id && matches!(s.status, cs_session::Status::Ready))
    });
    m.send(
        id,
        "Create a file named hello.txt in the current folder containing the word hi. Then run the shell command `touch made-by-shell` and tell me it worked.",
    )
    .unwrap();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(240), "turn never ended");
        let log = m.chat_log(id).unwrap();
        for i in &log {
            if let ChatItem::Permission { request_id, decision: None, .. } = i {
                m.respond(id, request_id, Decision::Allow).unwrap();
            }
        }
        if matches!(log.last(), Some(ChatItem::Done { .. })) {
            return log;
        }
        thread::sleep(Duration::from_millis(300));
    }
}

/// What the chat view needs: every tool call shown with a name and input,
/// every result tied to a call, and the permission cards telling what they ask.
fn check(log: &[ChatItem], work: &std::path::Path) {
    println!("{log:#?}");
    let uses: Vec<&str> = log
        .iter()
        .filter_map(|i| match i {
            ChatItem::ToolUse { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    for i in log {
        if let ChatItem::ToolResult { tool_use_id, .. } = i {
            assert!(uses.contains(&tool_use_id.as_str()), "result for unknown call {tool_use_id}");
        }
    }
    let asked: Vec<&ChatItem> = log.iter().filter(|i| matches!(i, ChatItem::Permission { .. })).collect();
    assert!(!asked.is_empty(), "no permission card came up");
    for p in asked {
        let ChatItem::Permission { input, .. } = p else { unreachable!() };
        let says = ["file_path", "path", "command"].iter().any(|k| input[*k].is_string());
        assert!(says, "the card can't tell what is asked: {input}");
    }
    assert!(work.join("hello.txt").exists(), "file not written");
    assert!(work.join("made-by-shell").exists(), "command not run");
}

fn manager(state: &std::path::Path) -> Manager {
    let sink: Sink = Arc::new(|_| {});
    let m = Manager::open(state.into(), sink).unwrap();
    m.set_settings(Settings {
        mode: Mode::Chat,
        // Ask about everything, whatever Claude Code's own default mode is.
        permission_mode: Some("default".into()),
        permissions: grade::Mode::Shadow,
        auto_titles: false,
        ..Settings::default()
    })
    .unwrap();
    m
}

#[test]
#[ignore = "needs kiro-cli and a Kiro login"]
fn kiro_chat_asks_and_shows_tools() {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_path = work.path().canonicalize().unwrap();
    let m = manager(state.path());
    m.trust_folder(&work_path.to_string_lossy()).unwrap();
    let s = m.create_engine(Some(work_path.to_string_lossy().into()), "kiro").unwrap();
    m.ensure(&s.id).unwrap();
    let log = run_turn(&m, &s.id);
    check(&log, &work_path);
    let files: Vec<String> = m.files(&s.id).unwrap().into_iter().map(|f| f.display).collect();
    assert!(files.contains(&"hello.txt".to_string()), "Files tab lists the written file: {files:?}");
}

#[test]
#[ignore = "needs the claude CLI and an account"]
fn claude_chat_asks_and_shows_tools() {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_path = work.path().canonicalize().unwrap();
    let m = manager(state.path());
    m.trust_folder(&work_path.to_string_lossy()).unwrap();
    let s = m.create(Some(work_path.to_string_lossy().into())).unwrap();
    m.ensure(&s.id).unwrap();
    let log = run_turn(&m, &s.id);
    check(&log, &work_path);
    let files: Vec<String> = m.files(&s.id).unwrap().into_iter().map(|f| f.display).collect();
    assert!(files.contains(&"hello.txt".to_string()), "Files tab lists the written file: {files:?}");
}

/// Start in terminal mode, switch to chat: the tab keeps running and answers.
fn switch_terminal_to_chat(engine: Option<&str>) {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_path = work.path().canonicalize().unwrap();
    let m = manager(state.path());
    m.trust_folder(&work_path.to_string_lossy()).unwrap();
    let mut settings = m.settings();
    settings.mode = Mode::Terminal;
    m.set_settings(settings.clone()).unwrap();
    let cwd = Some(work_path.to_string_lossy().into());
    let s = match engine {
        Some(e) => m.create_engine(cwd, e).unwrap(),
        None => m.create(cwd).unwrap(),
    };
    m.ensure(&s.id).unwrap();
    wait_until("terminal output", 60, || m.pty_snapshot(&s.id).unwrap().offset > 0);
    thread::sleep(Duration::from_secs(5));
    settings.mode = Mode::Chat;
    m.set_settings(settings).unwrap();
    thread::sleep(Duration::from_secs(3));
    let info = m.list().into_iter().find(|i| i.id == s.id).unwrap();
    println!("after switch: {:?} {:?} log={:#?}", info.status, info.prompt, m.chat_log(&s.id).unwrap());
    wait_until("chat ready", 120, || {
        m.list().iter().any(|i| i.id == s.id && i.status == cs_session::Status::Ready)
    });
    m.send(&s.id, "Reply with just the word PONG.").unwrap();
    wait_until("a reply", 180, || {
        m.chat_log(&s.id).unwrap().iter().any(|i| matches!(i, ChatItem::Text { text } if text.contains("PONG")))
    });
}

#[test]
#[ignore = "needs kiro-cli and a Kiro login"]
fn kiro_switches_terminal_to_chat() {
    switch_terminal_to_chat(Some("kiro"));
}

#[test]
#[ignore = "needs the claude CLI and an account"]
fn claude_switches_terminal_to_chat() {
    switch_terminal_to_chat(None);
}

/// Terminal mode: a Kiro tab still runs after the app restarts (a new Manager
/// on the same state, as on relaunch).
#[test]
#[ignore = "needs kiro-cli and a Kiro login"]
fn kiro_terminal_tab_survives_an_app_restart() {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // KIRO_CWD: a folder Kiro already trusts, so it gets past its own question.
    let work_path = std::env::var_os("KIRO_CWD")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| work.path().canonicalize().unwrap());
    let m = manager(state.path());
    let mut settings = m.settings();
    settings.mode = Mode::Terminal;
    m.set_settings(settings).unwrap();
    let s = m.create_engine(Some(work_path.to_string_lossy().into()), "kiro").unwrap();
    m.ensure(&s.id).unwrap();
    wait_until("terminal output", 60, || m.pty_snapshot(&s.id).unwrap().offset > 0);
    thread::sleep(Duration::from_secs(5));
    m.write(&s.id, b"\r").unwrap(); // past Kiro's own workspace question, into its chat
    thread::sleep(Duration::from_secs(5));
    m.write(&s.id, b"Reply with just the word ZEBRA.").unwrap();
    thread::sleep(Duration::from_millis(500));
    m.write(&s.id, b"\r").unwrap();
    wait_until("Kiro's session id", 90, || {
        m.list().iter().any(|i| i.id == s.id && i.engine_session.is_some())
    });
    let first = m.list().into_iter().find(|i| i.id == s.id).unwrap().engine_session;
    thread::sleep(Duration::from_secs(15)); // the reply
    m.shutdown();
    drop(m);

    let sink: Sink = Arc::new(|_| {});
    let m = Manager::open(state.path().into(), sink).unwrap();
    m.ensure(&s.id).unwrap();
    wait_until("terminal output", 60, || m.pty_snapshot(&s.id).unwrap().offset > 0);
    thread::sleep(Duration::from_secs(5));
    m.write(&s.id, b"\r").unwrap();
    thread::sleep(Duration::from_secs(8));
    let info = m.list().into_iter().find(|i| i.id == s.id).unwrap();
    let snap = m.pty_snapshot(&s.id).unwrap();
    println!("after restart: {:?} {:?}\n{}", info.status, info.prompt, {
        use base64::Engine;
        let t = String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(&snap.data).unwrap()).into_owned();
        t.chars().rev().take(2500).collect::<String>().chars().rev().collect::<String>()
    });
    assert_ne!(info.status, cs_session::Status::Exited, "Kiro exited after the restart");
    assert_eq!(info.engine_session, first, "the tab kept its Kiro conversation");
    let text = {
        use base64::Engine;
        String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(&snap.data).unwrap()).into_owned()
    };
    assert!(text.contains("ZEBRA"), "the earlier conversation is back");

    // Closed, it stays in Sessions history with Kiro's first prompt.
    m.close(&s.id).unwrap();
    let row = m.history().into_iter().find(|e| e.id == s.id).expect("in history");
    println!("history row: {row:?}");
    assert_eq!(row.engine.as_deref(), Some("kiro"));
    assert!(row.preview.as_deref().is_some_and(|p| p.contains("ZEBRA")), "Kiro's first prompt as the preview");
    assert!(row.last_active.is_some());
    m.shutdown();
}

/// Autonomous mode puts chat agents in Commonshell's sandbox, unless the
/// agent sandboxes itself (Toolbox's kiro-cli runs under `aim sandbox`;
/// macOS refuses a second sandbox inside it).
#[test]
#[ignore = "needs kiro-cli and a Kiro login"]
fn kiro_chat_starts_in_autonomous_mode() {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_path = work.path().canonicalize().unwrap();
    let m = manager(state.path());
    let mut settings = m.settings();
    settings.permissions = grade::Mode::Autonomous;
    m.set_settings(settings).unwrap();
    m.trust_folder(&work_path.to_string_lossy()).unwrap();
    let s = m.create_engine(Some(work_path.to_string_lossy().into()), "kiro").unwrap();
    m.ensure(&s.id).unwrap();
    wait_until("chat ready", 120, || {
        let i = m.list().into_iter().find(|i| i.id == s.id).unwrap();
        assert_ne!(i.status, cs_session::Status::Exited, "Kiro exited: {:#?}", m.chat_log(&s.id).unwrap());
        i.status == cs_session::Status::Ready
    });
    m.send(&s.id, "Reply with just the word PONG.").unwrap();
    wait_until("a reply", 180, || {
        m.chat_log(&s.id).unwrap().iter().any(|i| matches!(i, ChatItem::Text { text } if text.contains("PONG")))
    });
}

/// This Mac's kiro-cli (Toolbox's, via `aim sandbox`) is seen as sandboxing itself.
#[test]
#[ignore = "needs Toolbox's kiro-cli"]
fn toolbox_kiro_sandboxes_itself() {
    let home = std::env::home_dir().unwrap();
    for bin in [".toolbox/bin/kiro-cli", ".local/bin/kiro-cli"] {
        assert!(cs_session::sandbox::sandboxes_itself(&home.join(bin)), "{bin}");
    }
}

/// Antigravity chat mode through Commonshell's Manager (`agy acp --agent commonshell`).
#[test]
#[ignore = "needs agy and an Antigravity login"]
fn antigravity_chat_runs_through_manager() {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_path = work.path().canonicalize().unwrap();
    let m = manager(state.path());
    let cs = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug/cs")
        .canonicalize()
        .expect("build cs-cli first");
    m.set_agent(Some(cs_session::AgentSetup {
        args: Vec::new(),
        note: String::new(),
        mcp: vec![cs_session::acp::McpServer {
            name: "commonshell".into(),
            command: cs.display().to_string(),
            args: vec!["mcp".into()],
        }],
        recall: None,
        on_close: None,
    }));
    m.trust_folder(&work_path.to_string_lossy()).unwrap();
    let s = m.create_engine(Some(work_path.to_string_lossy().into()), "antigravity").unwrap();
    m.ensure(&s.id).unwrap();
    wait_until("antigravity chat ready", 120, || {
        let i = m.list().into_iter().find(|i| i.id == s.id).unwrap();
        assert_ne!(i.status, cs_session::Status::Exited, "Antigravity exited: {:#?}", m.chat_log(&s.id).unwrap());
        i.status == cs_session::Status::Ready
    });
    m.send(&s.id, "Reply with just the word PONG.").unwrap();
    wait_until("a reply", 180, || {
        let log = m.chat_log(&s.id).unwrap();
        for i in &log {
            if let ChatItem::Permission { request_id, decision: None, .. } = i {
                m.respond(&s.id, request_id, Decision::Allow).unwrap();
            }
        }
        matches!(log.last(), Some(ChatItem::Done { .. }))
    });
    let log = m.chat_log(&s.id).unwrap();
    println!("antigravity log: {log:#?}");
    assert!(
        log.iter().any(|i| matches!(i, ChatItem::Text { text } if text.contains("PONG"))),
        "expected PONG in chat log: {log:#?}"
    );
    m.shutdown();
}

/// `agy` started by hand in a shell tab, driven as a phone does: its
/// conversation reads as chat, its questions can be answered, and a message
/// sent to the tab gets a reply.
#[test]
#[ignore = "needs agy and an Antigravity login"]
fn antigravity_in_a_shell_tab_is_a_chat() {
    use cs_session::Status;
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let m = manager(state.path());
    let s = m.create_shell(Some(work.path().canonicalize().unwrap().to_string_lossy().into())).unwrap();
    m.ensure(&s.id).unwrap();
    let info = || m.list().into_iter().find(|i| i.id == s.id).unwrap();
    let question = |q: &str| info().prompt.is_some_and(|p| p.question.contains(q));
    thread::sleep(Duration::from_secs(2));
    m.write(&s.id, b"agy --mode accept-edits\r").unwrap();
    wait_until("agy noticed", 60, || info().cli_agent.is_some());
    wait_until("the trust question", 60, || question("trust"));
    m.answer(&s.id, "1").unwrap();
    wait_until("agy ready", 60, || info().status == Status::Ready && m.pty_screen(&s.id).unwrap().text.contains("Antigravity CLI"));
    thread::sleep(Duration::from_secs(3));
    m.send(&s.id, "Run the shell command `touch made.txt`, then reply with just the word PONG.").unwrap();
    wait_until("busy", 30, || info().status == Status::Busy);
    wait_until("the permission question", 120, || question("Run this command?"));
    m.answer(&s.id, "1").unwrap();
    wait_until("a reply", 120, || {
        m.chat_log(&s.id).unwrap().iter().any(|i| matches!(i, ChatItem::Text { text } if text.contains("PONG")))
    });
    wait_until("ready again", 30, || info().status == Status::Ready);
    assert!(work.path().join("made.txt").exists());
    let log = m.chat_log(&s.id).unwrap();
    assert!(matches!(&log[0], ChatItem::User { text } if text.starts_with("Run the shell command")), "{log:#?}");
    // Stop ends the turn, not agy.
    m.send(&s.id, "Write a 2000 word story about a lighthouse.").unwrap();
    wait_until("busy", 30, || info().status == Status::Busy);
    m.interrupt(&s.id).unwrap();
    wait_until("stopped", 30, || info().status == Status::Ready);
    assert!(info().cli_agent.is_some(), "agy quit");
    m.shutdown();
}

/// Codex in chat mode, through `cs codex-acp` and Codex's app server. Build
/// `cs` first (`cargo build -p cs-cli`); CS_CODEX_TEST_MODEL picks a model
/// that works for this account (the person's default may be throttled).
#[test]
#[ignore = "needs codex, its login, and target/debug/cs"]
fn codex_chat_asks_and_shows_tools() {
    let (state, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let work_path = work.path().canonicalize().unwrap();
    let m = manager(state.path());
    m.set_cs(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/cs"));
    if let Ok(model) = std::env::var("CS_CODEX_TEST_MODEL") {
        let mut settings = m.settings();
        let mut codex = cs_session::engines::find(&[], "codex").unwrap();
        codex.acp.extend(["-c".to_string(), format!("model=\"{model}\"")]);
        settings.engines = vec![codex];
        m.set_settings(settings).unwrap();
    }
    m.trust_folder(&work_path.to_string_lossy()).unwrap();
    let s = m.create_engine(Some(work_path.to_string_lossy().into()), "codex").unwrap();
    m.ensure(&s.id).unwrap();
    let log = run_turn(&m, &s.id);
    check(&log, &work_path);
}
