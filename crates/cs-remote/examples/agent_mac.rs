//! A stand-in Mac for trying the agent protocol end to end without the
//! desktop app: the real pairing (`cs_sync`), session manager and
//! `AgentServer`, with n0's relays on as in the app, and the real `claude`
//! (or `--claude <path>`), in its own state folder. The pairing code goes to
//! `<dir>/pair-code` (readable by this user only), never to the output.
//!
//! cargo run -p cs-remote --features server --example agent_mac -- <state dir> [--claude <path>] [--cs <path>] [--yolo]
//!
//! `--cs` gives other agents' tabs (Antigravity) the learning memory server, as
//! the app does. Set AGY_CONFIG_DIR to a scratch folder with it, or it rewrites
//! the app's Antigravity plugin.

use std::path::PathBuf;
use std::sync::Arc;

use cs_core::config::SyncConfig;
use cs_core::store::Store;
use cs_remote::{AgentServer, History, LiveFeed, SessionServer};
use cs_session::{Manager, SessionEvent, Settings, Sink};
use cs_sync::{Node, SharedStore};
use tokio::sync::{Mutex, broadcast};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(args.first().cloned().unwrap_or_else(|| "target/agent-mac".into()));
    let claude = match args.iter().position(|a| a == "--claude") {
        Some(i) => args.get(i + 1).cloned().expect("--claude needs a path"),
        None => {
            String::from_utf8(std::process::Command::new("sh").args(["-lc", "command -v claude"]).output()?.stdout)?
                .trim()
                .to_string()
        }
    };
    anyhow::ensure!(!claude.is_empty(), "no `claude` on PATH; pass --claude <path>");
    std::fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;

    let (tx, _) = broadcast::channel::<SessionEvent>(1024);
    let fanout = tx.clone();
    let sink: Sink = Arc::new(move |e| {
        let _ = fanout.send(e);
    });
    let manager = Manager::open(dir.join("sessions"), sink)?;
    manager.set_settings(Settings {
        // Tasks are chats that ask, all the same.
        mode: cs_session::Mode::Terminal,
        // A test Mac: your own agent, on whatever this `claude` is signed in with.
        agent_tasks: cs_session::tasks::AgentTasks {
            own_agents: true,
            billing: cs_session::tasks::Billing::ClaudeLogin,
            ..Default::default()
        },
        claude_path: Some(claude.clone()),
        auto_titles: false,
        permissions: match args.iter().any(|a| a == "--yolo") {
            true => cs_session::grade::Mode::Yolo,
            false => Settings::default().permissions,
        },
        ..Settings::default()
    })?;
    if let Some(i) = args.iter().position(|a| a == "--cs") {
        let cs = args.get(i + 1).cloned().expect("--cs needs a path");
        manager.set_agent(Some(cs_session::AgentSetup {
            args: Vec::new(),
            note: "You have Commonshell's learning memory (`memory_search`, `memory_record`).".into(),
            on_close: None,
            mcp: vec![cs_session::acp::McpServer { name: "commonshell".into(), command: cs, args: vec!["mcp".into()] }],
            recall: None,
        }));
    }
    let history: History = Arc::new(|_, _| Box::pin(async { anyhow::bail!("no test runs") }));
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory()?));
    let cfg = SyncConfig { device_name: Some("Agent test Mac".into()), relay: true, ..Default::default() };
    let m = manager.clone();
    let node = Node::start_with(store, &dir.join("node"), &cfg, move |router, trust| {
        let agent = AgentServer::new(m.clone(), trust.clone()).expect("agent tasks");
        router
            .accept(
                cs_remote::ALPN_SESSION,
                SessionServer::new(m, tx, trust).with_microbrowser(LiveFeed::new(), history),
            )
            .accept(cs_remote::ALPN_AGENT, agent)
    })
    .await?;
    // A fresh code whenever the file is gone (each pairs one agent).
    let code_file = dir.join("pair-code");
    let _ = std::fs::remove_file(&code_file);
    let write_code = async |node: &Node| -> anyhow::Result<()> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new();
        f.write(true).create_new(true);
        #[cfg(unix)]
        f.mode(0o600);
        f.open(&code_file)?.write_all(node.invite().await?.encode().as_bytes())?;
        Ok(())
    };
    write_code(&node).await?;
    let addr = node.endpoint().addr();
    println!("READY id={} claude={claude}", node.id());
    println!("relay={:?} direct={:?}", addr.relay_urls().collect::<Vec<_>>(), addr.ip_addrs().collect::<Vec<_>>());
    println!("pairing code (valid 10 min, one use) in {}; delete it for a new one", code_file.display());
    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            r = &mut stop => { r?; break; }
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {
                if !code_file.exists() {
                    write_code(&node).await?;
                    println!("new pairing code written");
                }
            }
        }
    }
    manager.shutdown();
    Ok(())
}
