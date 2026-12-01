//! Claude Code or Kiro started by hand in a shell tab is seen, and its
//! conversation reads as chat (for the phone). Own test binary: it points
//! HOME, CLAUDE_CONFIG_DIR and SHELL at stand-ins.

// Shell-script stand-ins for the agents.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cs_session::chat::ChatItem;
use cs_session::cli::Engine;
use cs_session::{Manager, SessionEvent, Sink};

#[cfg(unix)]
fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(100));
    }
}

fn users(items: &[ChatItem]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match i {
            ChatItem::User { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[cfg(unix)]
#[test]
fn agents_started_by_hand_in_a_shell_read_as_chat() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let home = root.join("home");
    let config = root.join("claude-config");
    let bin = root.join("bin");
    let project = root.join("my.project");
    for d in [&home, &config, &bin, &project] {
        fs::create_dir_all(d).unwrap();
    }
    // SAFETY: set before any thread in this test binary reads them.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("CLAUDE_CONFIG_DIR", &config);
        std::env::set_var("SHELL", "/bin/sh");
    }
    // Stand-ins that just wait: what matters is how `ps` shows them.
    executable(&bin.join("claude"), "#!/bin/sh\nsleep 60\n");
    executable(&bin.join("kiro-cli"), "#!/bin/sh\nsleep 60\n");

    let events = Arc::new(Mutex::new(Vec::new()));
    let e = events.clone();
    let sink: Sink = Arc::new(move |ev| e.lock().unwrap().push(ev));
    let m = Manager::open(root.join("state"), sink).unwrap();
    let shell = m.create_shell(Some(root.to_string_lossy().into())).unwrap();
    let id = shell.id.clone();
    let agent = |m: &Manager| m.list().into_iter().find(|s| s.id == id).and_then(|s| s.cli_agent);
    assert_eq!(agent(&m), None);
    thread::sleep(Duration::from_millis(800));

    // 1. Claude Code, in another folder than the tab's.
    let started = format!("cd '{}' && '{}' --continue\r", project.display(), bin.join("claude").display());
    m.write(&id, started.as_bytes()).unwrap();
    wait("claude to be seen", || agent(&m).map(|a| a.engine) == Some(Engine::Claude));
    assert!(events.lock().unwrap().iter().any(|e| matches!(e, SessionEvent::SessionsChanged)));
    let json = serde_json::to_value(m.list().into_iter().find(|s| s.id == id).unwrap()).unwrap();
    assert_eq!(json["cli_agent"], serde_json::json!({"engine": "claude"}));
    // Its transcript appears once the person says something.
    let folder = config.join("projects").join(cs_session::cli::claude_slug(&project));
    fs::create_dir_all(&folder).unwrap();
    let transcript = folder.join("claude-conv-1.jsonl");
    fs::write(&transcript, r#"{"type":"user","message":{"content":"hello from the terminal"}}"#.to_string() + "\n").unwrap();
    wait("the transcript", || users(&m.chat_log(&id).unwrap()) == ["hello from the terminal"]);
    // It grows: views are told to read it again.
    events.lock().unwrap().clear();
    let mut t = fs::read_to_string(&transcript).unwrap();
    t.push_str(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hi!"}]}}"#);
    t.push('\n');
    fs::write(&transcript, t).unwrap();
    wait("a chat reset", || events.lock().unwrap().iter().any(|e| matches!(e, SessionEvent::ChatReset { id: i } if *i == id)));
    assert!(m.chat_log(&id).unwrap().iter().any(|i| matches!(i, ChatItem::Text { text } if text == "Hi!")));

    // 2. Quitting it: the shell is a shell again.
    m.write(&id, b"\x03").unwrap();
    wait("claude to go", || agent(&m).is_none());
    assert!(m.chat_log(&id).unwrap().is_empty());

    // 3. Kiro, through a wrapper script.
    m.write(&id, format!("'{}' chat\r", bin.join("kiro-cli").display()).as_bytes()).unwrap();
    wait("kiro to be seen", || agent(&m).map(|a| a.engine) == Some(Engine::Kiro));
    let conv = home.join(".kiro/sessions/abc123/sess_hand");
    fs::create_dir_all(&conv).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let meta = serde_json::json!({"id": "sess_hand", "workspacePaths": [project.to_string_lossy()], "lastModifiedAt": now});
    fs::write(conv.join("session.json"), meta.to_string()).unwrap();
    fs::write(
        conv.join("messages.jsonl"),
        [
            r#"{"payload":{"type":"user","content":"make notes.md"}}"#,
            r#"{"payload":{"type":"assistant","operationType":"Say","content":"Done."}}"#,
        ]
        .join("\n"),
    )
    .unwrap();
    wait("kiro's chat", || users(&m.chat_log(&id).unwrap()) == ["make notes.md"]);
    let (tail, cut) = m.chat_log_tail(&id, 1 << 20).unwrap();
    assert!(!cut && matches!(tail.last(), Some(ChatItem::Text { text }) if text == "Done."));

    m.write(&id, b"\x03").unwrap();
    wait("kiro to go", || agent(&m).is_none());
    m.shutdown();
}
