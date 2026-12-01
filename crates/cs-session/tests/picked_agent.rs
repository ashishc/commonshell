//! A tab started from the New menu with one of the Claude Code agents runs
//! that agent (`--agent`), not the default one, and keeps it after a restart.

// Shell-script stand-ins for the agents.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cs_session::{Manager, Mode, Settings, Sink};

fn wait_for(path: &Path) -> String {
    let start = Instant::now();
    loop {
        if let Ok(t) = fs::read_to_string(path)
            && !t.is_empty()
        {
            return t;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "claude never started");
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn picked_agent_beats_the_default_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread in this test binary reads it.
    unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", dir.path().join("claude-config")) };
    let args = dir.path().join("args");
    let claude = dir.path().join("claude");
    fs::write(&claude, format!("#!/bin/sh\necho \"$@\" > '{}'\nsleep 30\n", args.display())).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let settings = Settings {
        mode: Mode::Terminal,
        claude_path: Some(claude.to_string_lossy().into()),
        agent: Some("planner".into()),
        ..Settings::default()
    };
    let cwd = Some(dir.path().to_string_lossy().to_string());
    let state = dir.path().join("state");
    let sink: Sink = Arc::new(|_| {});

    let m = Manager::open(state.clone(), sink.clone()).unwrap();
    m.set_settings(settings.clone()).unwrap();
    let plain = m.create_agent(cwd.clone()).unwrap();
    assert!(wait_for(&args).contains("--agent planner"), "default agent");
    assert_eq!(plain.claude_agent, None);

    fs::remove_file(&args).unwrap();
    let picked = m.create_claude_agent(cwd.clone(), "code-reviewer").unwrap();
    assert_eq!(picked.claude_agent.as_deref(), Some("code-reviewer"));
    let a = wait_for(&args);
    assert!(a.contains("--agent code-reviewer") && !a.contains("planner"), "{a}");
    m.shutdown();

    // After a restart the tab still runs the agent it was started with.
    fs::remove_file(&args).unwrap();
    let m = Manager::open(state, sink).unwrap();
    let back = m.list().into_iter().find(|s| s.id == picked.id).unwrap();
    assert_eq!(back.claude_agent.as_deref(), Some("code-reviewer"));
    m.ensure(&picked.id).unwrap();
    assert!(wait_for(&args).contains("--agent code-reviewer"));
    m.shutdown();
}
