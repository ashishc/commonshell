//! Terminal tabs take the title interactive Claude Code writes into its
//! transcript. Own test binary: it points CLAUDE_CONFIG_DIR at a temp dir.

// A shell-script stand-in for Claude Code.
#![cfg(unix)]

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cs_session::{Manager, Settings, Sink, TitleSource};

#[test]
fn terminal_tab_takes_claude_codes_title() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude-config");
    // SAFETY: set before any thread in this test binary reads it.
    unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", &config) };
    let claude = dir.path().join("claude");
    fs::write(&claude, "#!/bin/sh\nsleep 30\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let sink: Sink = Arc::new(|_| {});
    let m = Manager::open(dir.path().join("state"), sink).unwrap();
    m.set_settings(Settings {
        claude_path: Some(claude.to_string_lossy().into()),
        ..Settings::default()
    })
    .unwrap();
    let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();

    let project = config.join("projects").join("-tmp-x");
    fs::create_dir_all(&project).unwrap();
    let transcript = project.join(format!("{}.jsonl", s.id));
    fs::write(
        &transcript,
        r#"{"type":"user","message":{"content":"please explain the build setup"}}"#.to_string()
            + "\n",
    )
    .unwrap();
    wait(|| m.list()[0].title == "Explain the build setup");
    assert_eq!(m.list()[0].title_source, TitleSource::Prompt);

    let mut t = fs::read_to_string(&transcript).unwrap();
    t.push_str(r#"{"type":"ai-title","aiTitle":"Build setup walkthrough","sessionId":"x"}"#);
    fs::write(&transcript, t).unwrap();
    wait(|| m.list()[0].title == "Build setup walkthrough");
    assert_eq!(m.list()[0].title_source, TitleSource::Generated);
    m.shutdown();
}

fn wait(mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(15), "timed out");
        thread::sleep(Duration::from_millis(100));
    }
}
