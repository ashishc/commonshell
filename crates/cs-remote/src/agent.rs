//! Desktop side of the agent protocol (`commonshell/agent/1`): an AI agent
//! (Muse, say) paired with this Mac hands it tasks and reads their results,
//! as a peer on the same iroh endpoint as phones, so the same encryption,
//! relays and hole punching, and no server.
//!
//! An agent is not a device: it pairs with the same one-time code as a phone
//! but only on this protocol, and is kept in `sync/agents.json`, never in the
//! device registry. Sync, sessions and teams refuse it. Here it may only
//! (see `AGENT_COMMANDS`):
//! - `pair {token, name}`: pair with a code from Settings → Phone;
//! - `submit {title, prompt, context}`: start a task; each runs as a new chat
//!   tab ("Muse: <title>") in its own empty folder, so the person sees it and
//!   answers its permission prompts on the Mac as usual;
//! - `status {task}`: a task's status and, once done, its result;
//! - `tasks`: its own tasks.
//!
//! Frames as on the session protocol (`crate::read_frame`): requests
//! `{"id", "name", "args"}`, replies `{"id", "ok", "value" | "error"}`. No
//! events are pushed: nothing about other sessions reaches an agent.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use anyhow::{Result, anyhow, bail};
use cs_session::{ChatItem, Manager, Mode, Status};
use cs_sync::Trust;
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{read_frame, write_frame};

/// Everything an agent may ask. Anything else is refused.
pub const AGENT_COMMANDS: &[&str] = &["pair", "submit", "status", "tasks"];

const MAX_TITLE: usize = 120;
const MAX_TEXT: usize = 256 << 10;
/// Tasks kept per agent; the oldest records go first (their tabs stay).
const MAX_TASKS: usize = 500;

#[derive(Clone)]
pub struct AgentServer {
    manager: Manager,
    trust: Trust,
    /// `tasks.json`, and a folder per task under `work/`.
    dir: PathBuf,
    tasks: Arc<StdMutex<()>>,
}

impl std::fmt::Debug for AgentServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentServer").field("dir", &self.dir).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Task {
    id: String,
    /// The agent's key: only it can see this task.
    owner: String,
    session: String,
    title: String,
    created_at: String,
}

impl AgentServer {
    /// Tasks are recorded in `dir` and run in folders under `dir/work`, which
    /// is trusted for chat sessions (the folders start empty).
    pub fn new(manager: Manager, trust: Trust, dir: &Path) -> Result<Self> {
        let work = dir.join("work");
        std::fs::create_dir_all(&work)?;
        manager.trust_folder(&work.to_string_lossy())?;
        Ok(Self { manager, trust, dir: dir.to_path_buf(), tasks: Arc::default() })
    }

    async fn serve(&self, conn: Connection) -> Result<()> {
        let peer = conn.remote_id().to_string();
        let (mut send, mut recv) = conn.accept_bi().await?;
        while let Some(req) = read_frame(&mut recv).await? {
            let id = req["id"].clone();
            let name = req["name"].as_str().unwrap_or_default();
            if name != "pair" && !self.trust.is_agent(&peer) {
                let reply = json!({"id": id, "ok": false, "error": "not paired: pair this agent with a code from Settings → Phone"});
                write_frame(&mut send, &reply).await?;
                send.finish()?;
                conn.close(2u32.into(), b"not paired");
                bail!("refused agent request from unpaired peer {peer}");
            }
            let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
            let reply = match self.run(name, args, &peer).await {
                Ok(value) => json!({"id": id, "ok": true, "value": value}),
                Err(e) => json!({"id": id, "ok": false, "error": format!("{e:#}")}),
            };
            write_frame(&mut send, &reply).await?;
        }
        Ok(())
    }

    async fn run(&self, name: &str, args: Value, peer: &str) -> Result<Value> {
        if !AGENT_COMMANDS.contains(&name) {
            bail!("`{name}` is not available to an agent");
        }
        let this = self.clone();
        let (name, peer) = (name.to_string(), peer.to_string());
        // Starting a session spawns a process: keep it off the runtime.
        tokio::task::spawn_blocking(move || match name.as_str() {
            "pair" => {
                let token = text(&args, "token")?;
                let agent = args["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("Agent");
                let mac = this.trust.pair_agent(token, &peer, agent)?;
                Ok(json!({ "name": mac }))
            }
            "submit" => this.submit(&peer, &args),
            "status" => {
                let task = this.task(&peer, text(&args, "task")?)?;
                Ok(this.status(&task))
            }
            _ => {
                let tasks = this.load()?.into_iter().filter(|t| t.owner == peer);
                Ok(json!({ "tasks": tasks.map(|t| this.status(&t)).collect::<Vec<_>>() }))
            }
        })
        .await?
    }

    fn submit(&self, peer: &str, args: &Value) -> Result<Value> {
        let title = text(args, "title")?.trim();
        let prompt = text(args, "prompt")?.trim();
        let context = args["context"].as_str().unwrap_or_default().trim();
        if title.is_empty() || prompt.is_empty() {
            bail!("`title` and `prompt` must not be empty");
        }
        if prompt.len() + context.len() > MAX_TEXT {
            bail!("`prompt` and `context` are too long (at most {} KB together)", MAX_TEXT >> 10);
        }
        if self.manager.settings().mode != Mode::Chat {
            bail!("this Mac runs Claude in Terminal mode; switch Commonshell to Chat mode to take tasks from agents");
        }
        let title: String = title.chars().take(MAX_TITLE).collect();
        let id = random_id();
        let folder = self.dir.join("work").join(&id);
        std::fs::create_dir_all(&folder)?;
        let session = self.manager.create(Some(folder.to_string_lossy().into_owned()))?;
        let agent = self.trust.agents().into_iter().find(|a| a.id == peer).map_or("Agent".into(), |a| a.name);
        let started = (|| {
            self.manager.rename(&session.id, &format!("{agent}: {title}"))?;
            let message = match context.is_empty() {
                true => prompt.to_string(),
                false => format!("{prompt}\n\n<context>\n{context}\n</context>"),
            };
            self.manager.send(&session.id, &message)
        })();
        if let Err(e) = started {
            let _ = self.manager.close(&session.id);
            return Err(e);
        }
        let task = Task {
            id,
            owner: peer.to_string(),
            session: session.id,
            title,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        {
            let _held = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            let mut tasks = self.load()?;
            tasks.push(task.clone());
            let mine = tasks.iter().filter(|t| t.owner == peer).count();
            if mine > MAX_TASKS {
                let mut drop = mine - MAX_TASKS;
                tasks.retain(|t| {
                    t.owner != peer || drop == 0 || {
                        drop -= 1;
                        false
                    }
                });
            }
            self.save(&tasks)?;
        }
        Ok(self.status(&task))
    }

    /// The task, if `peer` owns it. Someone else's reads as missing.
    fn task(&self, peer: &str, id: &str) -> Result<Task> {
        self.load()?.into_iter().find(|t| t.id == id && t.owner == peer).ok_or_else(|| anyhow!("no task {id}"))
    }

    fn status(&self, task: &Task) -> Value {
        let base = |status: &str| json!({"task": task.id, "title": task.title, "created_at": task.created_at, "status": status});
        let Some(info) = self.manager.list().into_iter().find(|s| s.id == task.session) else {
            return base("closed");
        };
        let log = self.manager.chat_log(&task.session).unwrap_or_default();
        let (state, result) = outcome(&log, info.status);
        let mut value = base(state);
        if let Some(result) = result {
            value["result"] = json!(result);
        }
        value
    }

    fn load(&self) -> Result<Vec<Task>> {
        match std::fs::read(self.dir.join("tasks.json")) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, tasks: &[Task]) -> Result<()> {
        let path = self.dir.join("tasks.json");
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(tasks)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

/// A task's state from its chat log: the first turn's end decides it.
/// `running`, `waiting` (for a permission answer on the Mac), `done` or
/// `failed`, with the reply text once it ended.
fn outcome(log: &[ChatItem], status: Status) -> (&'static str, Option<String>) {
    let mut reply = Vec::new();
    for item in log.iter().skip_while(|i| !matches!(i, ChatItem::User { .. })).skip(1) {
        match item {
            ChatItem::Text { text } => reply.push(text.trim().to_string()),
            ChatItem::Done { is_error, result, .. } => {
                let text = reply.join("\n\n");
                let text = if text.is_empty() { result.clone().unwrap_or_default() } else { text };
                return (if *is_error { "failed" } else { "done" }, Some(text));
            }
            _ => {}
        }
    }
    match status {
        Status::Waiting => ("waiting", None),
        Status::Exited => {
            let notice = log.iter().rev().find_map(|i| match i {
                ChatItem::Notice { text } => Some(text.clone()),
                _ => None,
            });
            ("failed", Some(notice.unwrap_or_else(|| "Claude stopped before finishing".into())))
        }
        _ => ("running", None),
    }
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key].as_str().ok_or_else(|| anyhow!("missing `{key}`"))
}

fn random_id() -> String {
    use rand::RngExt;
    (0..24).map(|_| format!("{:x}", rand::rng().random_range(0..16u8))).collect()
}

impl ProtocolHandler for AgentServer {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        self.serve(conn).await.map_err(|e| AcceptError::from_boxed(e.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(text: &str) -> ChatItem {
        ChatItem::Done {
            is_error: false,
            result: Some(text.into()),
            input_tokens: None,
            output_tokens: None,
            duration_ms: None,
            denied: vec![],
        }
    }

    #[test]
    fn the_first_turn_decides_a_task() {
        let user = ChatItem::User { text: "do it".into() };
        let said = ChatItem::Text { text: "the answer".into() };
        assert_eq!(outcome(&[], Status::Busy), ("running", None));
        assert_eq!(outcome(&[user.clone()], Status::Waiting), ("waiting", None));
        assert_eq!(
            outcome(&[user.clone(), said.clone(), done("ok")], Status::Ready),
            ("done", Some("the answer".into()))
        );
        // No text: Claude's own summary.
        assert_eq!(outcome(&[user.clone(), done("ok")], Status::Ready), ("done", Some("ok".into())));
        // A text before the prompt (a notice, say) isn't the reply.
        assert_eq!(outcome(&[said, user, done("x")], Status::Ready), ("done", Some("x".into())));
    }
}
