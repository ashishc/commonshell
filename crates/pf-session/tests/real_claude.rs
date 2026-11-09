//! Runs the installed `claude` CLI (uses a few cents of quota):
//! `cargo test -p pf-session --test real_claude -- --ignored --nocapture`

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pf_session::{ChatItem, Manager, Mode, Settings, Sink, Status};

fn wait_until(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "timed out waiting for {what}"
        );
        thread::sleep(Duration::from_millis(200));
    }
}

#[test]
#[ignore = "needs the claude CLI and an account"]
fn chat_survives_switch_to_terminal_and_back() {
    let state = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let sink: Sink = Arc::new(|_| {});
    let m = Manager::open(state.path().into(), sink).unwrap();
    let mut settings = Settings {
        mode: Mode::Chat,
        model: Some("haiku".into()),
        ..Settings::default()
    };
    m.set_settings(settings.clone()).unwrap();

    let s = m
        .create(Some(work.path().to_string_lossy().into()))
        .unwrap();
    m.send(&s.id, "Remember the codeword PELICAN. Reply with just OK.")
        .unwrap();
    wait_until("first reply", 90, || {
        m.chat_log(&s.id)
            .unwrap()
            .iter()
            .any(|i| matches!(i, ChatItem::Done { .. }))
    });

    settings.mode = Mode::Terminal;
    m.set_settings(settings.clone()).unwrap();
    wait_until("terminal output", 30, || {
        m.pty_snapshot(&s.id).unwrap().offset > 0
    });
    assert_eq!(m.list()[0].status, Status::Ready);

    settings.mode = Mode::Chat;
    m.set_settings(settings).unwrap();
    let log = m.chat_log(&s.id).unwrap();
    println!("history after switching back: {log:#?}");
    assert!(
        log.iter()
            .any(|i| matches!(i, ChatItem::User { text } if text.contains("PELICAN"))),
        "history was reloaded"
    );

    m.send(&s.id, "What was the codeword? One word.").unwrap();
    wait_until("second reply", 90, || {
        m.list()[0].status == Status::Ready
            && matches!(
                m.chat_log(&s.id).unwrap().last(),
                Some(ChatItem::Done { .. })
            )
    });
    let reply = m
        .chat_log(&s.id)
        .unwrap()
        .into_iter()
        .rev()
        .find_map(|i| match i {
            ChatItem::Text { text } => Some(text),
            _ => None,
        });
    println!("reply: {reply:?}");
    assert!(
        reply.unwrap_or_default().to_uppercase().contains("PELICAN"),
        "conversation resumed"
    );
    m.shutdown();
}

#[test]
#[ignore = "needs the claude CLI and an account"]
fn stop_a_turn_then_send_another() {
    let state = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let sink: Sink = Arc::new(|_| {});
    let m = Manager::open(state.path().into(), sink).unwrap();
    m.set_settings(Settings {
        mode: Mode::Chat,
        model: Some("haiku".into()),
        auto_titles: false,
        ..Settings::default()
    })
    .unwrap();
    let s = m
        .create(Some(work.path().to_string_lossy().into()))
        .unwrap();
    m.send(
        &s.id,
        "Write a numbered list of 300 different animals, one per line, no intro.",
    )
    .unwrap();
    wait_until("the turn to start", 60, || {
        m.list()[0].status == Status::Busy
    });
    thread::sleep(Duration::from_secs(3));

    let stopped_at = Instant::now();
    m.interrupt(&s.id).unwrap();
    wait_until("the turn to stop", 20, || {
        m.list()[0].status == Status::Ready
    });
    println!("stopped in {:?}", stopped_at.elapsed());
    let log = m.chat_log(&s.id).unwrap();
    assert!(
        log.iter()
            .any(|i| matches!(i, ChatItem::Notice { text } if text == "Stopped."))
    );
    let done = log
        .iter()
        .filter(|i| matches!(i, ChatItem::Done { .. }))
        .count();
    assert_eq!(done, 1, "the interrupted turn ended: {log:?}");

    m.send(&s.id, "Ignore that. Reply with just the word PONG.")
        .unwrap();
    wait_until("a reply to the new message", 90, || {
        m.chat_log(&s.id)
            .unwrap()
            .iter()
            .filter(|i| matches!(i, ChatItem::Done { .. }))
            .count()
            == 2
    });
    let log = m.chat_log(&s.id).unwrap();
    let last_text = log.iter().rev().find_map(|i| match i {
        ChatItem::Text { text } => Some(text.clone()),
        _ => None,
    });
    assert!(last_text.unwrap_or_default().contains("PONG"), "{log:?}");
    m.shutdown();
}

#[test]
#[ignore = "needs the claude CLI and an account"]
fn a_terminal_session_used_as_chat() {
    let state = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let sink: Sink = Arc::new(|_| {});
    let m = Manager::open(state.path().into(), sink).unwrap();
    m.set_settings(Settings {
        mode: Mode::Terminal,
        model: Some("haiku".into()),
        auto_titles: false,
        // Ask before writing, whatever the account's own default is.
        permission_mode: Some("default".into()),
        ..Settings::default()
    })
    .unwrap();
    let s = m
        .create(Some(work.path().to_string_lossy().into()))
        .unwrap();
    m.resize(&s.id, 100, 40).unwrap();
    thread::sleep(Duration::from_secs(4));
    // A new folder asks first whether to trust it: a menu like any other.
    if let Some(p) = m.list()[0].prompt.clone() {
        println!("first menu: {} {:?}", p.question, p.options);
        let yes = p
            .options
            .iter()
            .find(|o| o.label.starts_with("Yes"))
            .unwrap();
        m.answer(&s.id, &yes.key).unwrap();
        thread::sleep(Duration::from_secs(3));
    }

    m.send(
        &s.id,
        "Create a file named hello.txt containing the word hi. Use the Write tool.",
    )
    .unwrap();
    let screen = |m: &Manager| {
        use base64::Engine;
        let snap = m.pty_snapshot(&s.id).unwrap();
        let mut sc = pf_session::terminal::Screen::new(40, 100);
        sc.feed(
            &base64::engine::general_purpose::STANDARD
                .decode(snap.data)
                .unwrap(),
        );
        sc.text()
    };
    let start = Instant::now();
    while m.list()[0].prompt.is_none() {
        if start.elapsed() > Duration::from_secs(90) {
            panic!("no menu; the screen shows:\n{}", screen(&m));
        }
        thread::sleep(Duration::from_millis(300));
    }
    let info = m.list()[0].clone();
    let p = info.prompt.unwrap();
    println!(
        "menu: {}\n  detail: {:?}\n  options: {:?}",
        p.question, p.detail, p.options
    );
    assert_eq!(info.status, Status::Waiting);
    assert!(p.question.ends_with('?'));
    assert!(p.options[0].label.starts_with("Yes"), "{:?}", p.options);
    m.answer(&s.id, &p.options[0].key).unwrap();
    wait_until("the file", 90, || work.path().join("hello.txt").exists());
    wait_until("the menu to go", 20, || m.list()[0].prompt.is_none());

    // Read back as chat: the transcript has the request and the reply.
    wait_until("the reply in the transcript", 60, || {
        let log = m.chat_log(&s.id).unwrap();
        let asked = log
            .iter()
            .position(|i| matches!(i, ChatItem::User { text } if text.contains("hello.txt")));
        asked.is_some_and(|n| log[n..].iter().any(|i| matches!(i, ChatItem::Text { .. })))
    });
    m.shutdown();
}
