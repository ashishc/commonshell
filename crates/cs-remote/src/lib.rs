//! Continue sessions from a paired phone: a session protocol on the same iroh
//! endpoint as sync (`cs_sync::Node`), so it is peer to peer, end-to-end
//! encrypted, works across networks via hole punching or the encrypted relay
//! fallback, and only paired devices get in.
//!
//! One bidirectional stream per connection, length-prefixed JSON frames:
//! - phone → desktop: `{"id": 7, "name": "send", "args": {...}}`
//! - desktop → phone: `{"id": 7, "ok": true, "value": {...}}` or
//!   `{"id": 7, "ok": false, "error": "..."}`, and pushed
//!   `{"event": <cs_session::SessionEvent>}` (chat events only), and
//!   `{"event": {"type": "microbrowser", "event": {...}}}` for web tests
//!   running on the desktop (see `LiveFeed`).
//!
//! The phone gets chat mode: it can list and reopen sessions, read their
//! history, send messages and answer permission requests, in chat and
//! terminal tabs alike (a terminal tab's menus are answered by option, see
//! `Manager::answer`). It can't type keys into a terminal or change the
//! desktop's settings, except the Terminal/Chat mode.

use anyhow::{Context, Result, bail};
use iroh::endpoint::{RecvStream, SendStream};
use serde_json::Value;

#[cfg(feature = "server")]
mod agent;
#[cfg(feature = "server")]
pub mod agent_access;
#[cfg(feature = "server")]
mod browsers;
mod client;
#[cfg(feature = "server")]
mod push;
#[cfg(feature = "server")]
mod server;
pub mod wake;

#[cfg(feature = "server")]
pub use agent::{AGENT_COMMANDS, AgentServer};
#[cfg(feature = "server")]
pub use browsers::RemoteBrowsers;
pub use client::RemoteClient;
#[cfg(feature = "server")]
pub use push::Push;
#[cfg(feature = "server")]
pub use server::{Assistant, History, LiveFeed, Projects, Scheduling, SessionServer, Team};

pub const ALPN_SESSION: &[u8] = b"commonshell/session/1";
/// AI agents handing this Mac tasks (see `AgentServer`); new, so no old name.
pub const ALPN_AGENT: &[u8] = b"commonshell/agent/1";

/// Commands a paired phone may run. Everything else is refused.
pub const PHONE_COMMANDS: &[&str] = &[
    "list",
    "history",
    // Deep search of closed sessions' conversations: read only, results capped.
    "history_search",
    "chat_log",
    // Files: the session folder only (`cs_session::workspace` refuses paths
    // outside it), plus viewing files the session touched elsewhere. Not
    // `file_import`, which copies from paths on the Mac.
    "files",
    "file_view",
    "file_version",
    "dir_list",
    "file_search",
    "file_save",
    "file_create",
    "file_rename",
    "file_delete",
    "file_upload",
    "send",
    "respond",
    "answer",
    "interrupt",
    "reopen",
    "create",
    // The desktop's New ▾ choices: a Commonshell agent, its own worktree, or
    // another coding agent (Kiro, OpenCode), in a folder on the Mac, like `create`.
    "create_agent",
    "create_worktree",
    "create_engine",
    "engines",
    "agents",
    // A terminal tab's screen as text, read-only (no `write` or `resize`).
    "pty_screen",
    // Settings → Permissions: what is trusted, and taking trust back.
    "permissions",
    "revoke_trust",
    // Settings, except the fields that name a program to run or where pairing
    // links point (`PHONE_KEEPS_SETTINGS`, kept by the server).
    "set_settings",
    "ensure",
    "restart",
    "rename",
    "close",
    "set_mode",
    "wake_info",
    "microbrowser_replay",
    "test_runs",
    "screenshot",
    "browse",
    // Team management: the desktop's Teams screen (answered by the desktop, see
    // `SessionServer::with_team`). `team` is the team library and sync; `teams`
    // is the teams' own calls (create, invite, members, roles, sync).
    "team",
    "teams",
    // Scheduled sessions (answered by the desktop, see `SessionServer::with_scheduling`).
    "schedule",
    // CSPA: its projects and chat, and answering its cards, approvals included
    // (answered by the desktop, see `SessionServer::with_assistant`).
    "assistant",
    // Projects: goals and their tasks (answered by the desktop, see `SessionServer::with_projects`).
    "projects",
    // Learning memory: what the agents learned, token use, and the memory
    // settings (answered by the desktop, see `SessionServer::with_memory`).
    "knowledge",
    "knowledge_graph",
    "knowledge_node",
    "usage",
    "memory_settings",
    "memory_set",
    // The phone web app's diagnostics for the screens above (`client_log`),
    // appended to a file on the Mac; answered by the same `memory` handler.
    "client_log",
    // Web push for the phone web app, per device (`Push`).
    "push_key",
    "push_subscribe",
    "push_unsubscribe",
    // The Commonshell browser extension lending its browser to agents
    // (`RemoteBrowsers`, answered on the connection itself).
    "remote_browser_attach",
    "remote_browser_result",
    "remote_browser_ping",
];

const MAX_FRAME: usize = 16 << 20;

async fn write_frame(send: &mut SendStream, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    send.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    send.write_all(&bytes).await?;
    Ok(())
}

/// The next frame, or `None` when the other side finished the stream.
async fn read_frame(recv: &mut RecvStream) -> Result<Option<Value>> {
    let mut len = [0u8; 4];
    match recv.read_exact(&mut len).await {
        Ok(()) => {}
        Err(iroh::endpoint::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(e).context("connection lost"),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        bail!("frame too large ({len} bytes)");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await.context("connection lost")?;
    Ok(Some(serde_json::from_slice(&buf)?))
}

#[cfg(test)]
mod phone_command_tests {
    use super::PHONE_COMMANDS;

    /// The list is what a paired phone may do: each once, and nothing that
    /// reaches a worker's gate directly.
    #[test]
    fn a_phone_gets_the_assistant_but_not_the_workers_calls() {
        assert!(PHONE_COMMANDS.contains(&"assistant"));
        for worker in ["gate", "project_report"] {
            assert!(!PHONE_COMMANDS.contains(&worker), "{worker}");
        }
        let mut once = PHONE_COMMANDS.to_vec();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), PHONE_COMMANDS.len());
    }
}
