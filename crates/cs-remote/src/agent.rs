//! Desktop side of the agent protocol (`commonshell/agent/1`): an AI agent
//! (Muse, say) paired with this Mac hands it tasks and reads their results,
//! as a peer on the same iroh endpoint as phones, so the same encryption,
//! relays and hole punching. A relay may carry the traffic; it can't read it.
//!
//! The rules (`cs_session::tasks`), all enforced here on the Mac:
//! - no agent can pair and no task is taken until the person has said, in
//!   Settings, that they run every agent they pair themselves;
//! - a task always asks before a tool use, whatever the global mode;
//! - tasks run on an API key unless the person chose their Claude login;
//! - each agent has a daily cap and a limit on unfinished tasks.
//!
//! An agent is not a device: it pairs with the same one-time code as a phone
//! but only on this protocol, and is kept in `sync/agents.json`, never in the
//! device registry. Sync, sessions and teams refuse it. Here it may only
//! (see `AGENT_COMMANDS`):
//! - `pair {token, name}`: pair with a code from Settings → Phone;
//! - `submit {title, prompt, context, agent?}`: start a task; each runs as a
//!   new chat tab ("Muse: <title>") in its own empty folder, so the person
//!   sees it and answers its permission prompts on the Mac as usual;
//! - `continue {task, prompt, context}`: a follow-up in the same agent
//!   session (same tab, same conversation) as one of its own tasks, as a new
//!   task; a closed tab is reopened and its conversation resumed;
//! - `status {task}`: a task's status and, once done, its result;
//! - `tasks`: its own tasks;
//! - `close {task, force?}`: close one of its own tasks' tab (see `close`).
//!
//! Claude does the tasks. When its usage limit ends a task's turn, Antigravity
//! takes the task over in a new tab in the same folder (see `hand_over`),
//! unless the task asked for `agent: "claude"`; `agent: "antigravity"` starts
//! it there.
//!
//! The Mac never closes an agent's task on its own, not when it is done and
//! not when a follow-up chain looks finished: the agent decides, and closes it.
//!
//! Frames as on the session protocol (`crate::read_frame`): requests
//! `{"id", "name", "args"}`, replies `{"id", "ok", "value" | "error"}`. No
//! events are pushed: nothing about other sessions reaches an agent.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use anyhow::{Result, anyhow, bail};
use cs_session::chat::{self, Limit};
use cs_session::{ChatItem, Manager, Status};
use cs_sync::Trust;
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{read_frame, write_frame};

/// Everything an agent may ask. Anything else is refused.
pub const AGENT_COMMANDS: &[&str] = &["pair", "submit", "continue", "status", "tasks", "close"];

const MAX_TITLE: usize = 120;
const MAX_TEXT: usize = 256 << 10;
/// Tasks kept per agent; the oldest records go first (their tabs stay).
const MAX_TASKS: usize = 500;
/// How long a reopened or restored tab may take to start before a follow-up.
const START_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
/// How long a forced close waits for an interrupted turn to stop.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// How often to look for tasks that Claude's limit stopped.
const LIMIT_CHECK: std::time::Duration = std::time::Duration::from_secs(1);
/// How much of Claude's conversation the agent taking over gets (its end).
const MAX_HANDOVER: usize = 60 << 10;

const CLAUDE: &str = cs_session::engines::CLAUDE;
/// The agent that takes over when Claude's limit is used up.
const FALLBACK: &str = "antigravity";

#[derive(Clone)]
pub struct AgentServer {
    manager: Manager,
    trust: Trust,
    /// `tasks.json`, and a folder per task under `work/`.
    dir: PathBuf,
    tasks: Arc<StdMutex<()>>,
    /// Held while a task starts, so two submits at once can't both fit under a limit.
    starting: Arc<StdMutex<()>>,
    /// Held while a task moves to another tab, or closes: never both at once.
    moving: Arc<StdMutex<()>>,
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
    /// Which user message of the session this task is (0 for a submitted
    /// task); its reply is the task's result.
    #[serde(default)]
    turn: usize,
    /// The task this one follows up, in the same session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    continues: Option<String>,
    /// The only agent that may do it. `None`: Claude, then `FALLBACK` if
    /// Claude's limit is used up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    /// Claude's limit stopped it, and `FALLBACK` took over (or could not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback: Option<Fallback>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Fallback {
    /// The Claude session the task was in.
    from: String,
    limit: Limit,
    /// Why `FALLBACK` could not take over; the task then stays with Claude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl Task {
    /// The agent doing it now.
    fn agent(&self) -> &str {
        match &self.fallback {
            Some(Fallback { error: None, .. }) => FALLBACK,
            _ => self.agent.as_deref().unwrap_or(CLAUDE),
        }
    }
}

impl AgentServer {
    /// Tasks are recorded in the manager's `agent_tasks_dir` and run in folders
    /// under its `work/`, which is trusted for chat sessions (the folders start
    /// empty) and always runs them as chats that ask (`cs_session::tasks`).
    pub fn new(manager: Manager, trust: Trust) -> Result<Self> {
        let dir = manager.agent_tasks_dir();
        let work = dir.join("work");
        std::fs::create_dir_all(&work)?;
        manager.trust_folder(&work.to_string_lossy())?;
        let this = Self {
            manager,
            trust,
            dir,
            tasks: Arc::default(),
            starting: Arc::default(),
            moving: Arc::default(),
        };
        this.spawn_limit_watcher();
        Ok(this)
    }

    /// Hands over tasks that Claude's limit stopped, whether or not their
    /// agent is asking for their status.
    fn spawn_limit_watcher(&self) {
        let (manager, trust, dir) = (self.manager.clone(), self.trust.clone(), self.dir.clone());
        let (tasks, starting, moving) = (
            Arc::downgrade(&self.tasks),
            Arc::downgrade(&self.starting),
            Arc::downgrade(&self.moving),
        );
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(LIMIT_CHECK);
                // The server is gone.
                let (Some(tasks), Some(starting), Some(moving)) =
                    (tasks.upgrade(), starting.upgrade(), moving.upgrade())
                else {
                    return;
                };
                let limited = manager.limited();
                if limited.is_empty() {
                    continue;
                }
                let this = Self {
                    manager: manager.clone(),
                    trust: trust.clone(),
                    dir: dir.clone(),
                    tasks,
                    starting,
                    moving,
                };
                for task in this.load().unwrap_or_default() {
                    if limited.contains(&task.session)
                        && let Some(limit) = this.to_hand_over(&task)
                        && let Err(e) = this.hand_over(&task, limit)
                    {
                        eprintln!("task {}: {e:#}", task.id);
                    }
                }
            }
        });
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
                this.own_agents()?;
                let token = text(&args, "token")?;
                let agent = args["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("Agent");
                let mac = this.trust.pair_agent(token, &peer, agent)?;
                Ok(json!({ "name": mac }))
            }
            "submit" => this.submit(&peer, &args),
            "continue" => this.follow_up(&peer, &args),
            "status" => {
                let task = this.task(&peer, text(&args, "task")?)?;
                Ok(this.status(&task))
            }
            "close" => this.close(&peer, &args),
            "tasks" => {
                let tasks = this.load()?.into_iter().filter(|t| t.owner == peer);
                Ok(json!({ "tasks": tasks.map(|t| this.status(&t)).collect::<Vec<_>>() }))
            }
            other => bail!("`{other}` is not available to an agent"),
        })
        .await?
    }

    fn submit(&self, peer: &str, args: &Value) -> Result<Value> {
        let title = text(args, "title")?.trim();
        if title.is_empty() {
            bail!("`title` and `prompt` must not be empty");
        }
        let message = message(args)?;
        let agent = match args["agent"].as_str().map(str::trim) {
            None | Some("" | "auto") => None,
            Some(a @ (CLAUDE | FALLBACK)) => Some(a.to_string()),
            Some(other) => bail!("no agent called {other}: use auto, {CLAUDE} or {FALLBACK}"),
        };
        let _one_at_a_time = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        self.may_start(peer, agent.as_deref() != Some(FALLBACK))?;
        let title: String = title.chars().take(MAX_TITLE).collect();
        let id = random_id();
        let folder = self.dir.join("work").join(&id);
        std::fs::create_dir_all(&folder)?;
        let name = self.tab_name(peer, &title);
        let session = match agent.as_deref() {
            Some(FALLBACK) => {
                let session = self.start_fallback(&folder.to_string_lossy(), &name)?;
                self.first_message(&session, &message)?;
                session
            }
            _ => {
                let session = self.manager.create(Some(folder.to_string_lossy().into_owned()))?.id;
                let started = (|| {
                    self.manager.rename(&session, &name)?;
                    self.manager.send(&session, &message)
                })();
                if let Err(e) = started {
                    let _ = self.manager.close(&session);
                    return Err(e);
                }
                session
            }
        };
        let task = Task {
            id,
            owner: peer.to_string(),
            session,
            title,
            created_at: chrono::Utc::now().to_rfc3339(),
            turn: 0,
            continues: None,
            agent,
            fallback: None,
        };
        self.record(peer, &task)?;
        Ok(self.status(&task))
    }

    /// What a task's tab is called: the agent it is for, and its title.
    fn tab_name(&self, peer: &str, title: &str) -> String {
        let agent = self.trust.agents().into_iter().find(|a| a.id == peer).map_or("Agent".into(), |a| a.name);
        format!("{agent}: {title}")
    }

    /// Send a new tab its task, or close the tab if it can't take it.
    fn first_message(&self, session: &str, message: &str) -> Result<()> {
        self.manager.send(session, message).inspect_err(|_| {
            let _ = self.manager.close(session);
        })
    }

    /// Open a `FALLBACK` tab in `folder` and wait until it takes messages.
    /// It gets the same memory as Claude's tabs: the folder is the project.
    fn start_fallback(&self, folder: &str, name: &str) -> Result<String> {
        let session = self.manager.create_engine(Some(folder.to_string()), FALLBACK)?.id;
        let _ = self.manager.rename(&session, &format!("{name} (Antigravity)"));
        let status = self.wait_started(&session);
        if status == Some(Status::Ready) {
            return Ok(session);
        }
        let why = last_notice(&self.manager.chat_log(&session).unwrap_or_default());
        let _ = self.manager.close(&session);
        let why = why.unwrap_or_else(|| "it did not start in time".into());
        if why.contains("Authentication required") {
            bail!("Antigravity is not signed in on this Mac: run `agy` in a terminal there and sign in with Google");
        }
        bail!("Antigravity did not start: {why}")
    }

    /// The session's status once it has started, or `START_WAIT` has passed.
    fn wait_started(&self, session: &str) -> Option<Status> {
        let started = std::time::Instant::now();
        loop {
            let status = self.manager.list().into_iter().find(|s| s.id == session).map(|s| s.status);
            match status {
                Some(Status::Starting | Status::Stopped) if started.elapsed() < START_WAIT => {
                    std::thread::sleep(std::time::Duration::from_millis(200))
                }
                other => return other,
            }
        }
    }

    /// The limit that stopped this task, if `FALLBACK` should take it over:
    /// it may, it hasn't tried, and the task is its session's last turn.
    fn to_hand_over(&self, task: &Task) -> Option<Limit> {
        if task.agent.is_some() || task.fallback.is_some() {
            return None;
        }
        let limit = self.manager.limit(&task.session)?;
        (self.users(&task.session) == task.turn + 1).then_some(limit)
    }

    /// Claude's limit stopped `task`: give it to `FALLBACK`, in a new tab in
    /// the same folder, with what Claude had done so far. The task keeps its
    /// id. Claude's tab stays open until the agent closes the task.
    fn hand_over(&self, task: &Task, limit: Limit) -> Result<()> {
        let Some(tab) = self.manager.list().into_iter().find(|s| s.id == task.session) else { return Ok(()) };
        let message = handover_message(&self.manager.chat_log(&task.session)?, &limit.message);
        let started = self.start_fallback(&tab.cwd, &self.tab_name(&task.owner, &task.title));
        let _held = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        // Closed, or sent on by the person, while Antigravity started.
        if self.to_hand_over(task).is_none() {
            if let Ok(session) = started {
                let _ = self.manager.close(&session);
            }
            return Ok(());
        }
        let sent = started.and_then(|session| self.first_message(&session, &message).map(|()| session));
        let _tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        let mut tasks = self.load()?;
        if let Some(t) = tasks.iter_mut().find(|t| t.id == task.id) {
            let error = sent.as_ref().err().map(|e| format!("{e:#}"));
            t.fallback = Some(Fallback { from: task.session.clone(), limit, error });
            if let Ok(session) = sent {
                t.session = session;
                t.turn = 0;
            }
        }
        self.save(&tasks)
    }

    /// A follow-up to one of `peer`'s tasks, sent into that task's session
    /// so its agent has the conversation so far. A new task for the new turn.
    fn follow_up(&self, peer: &str, args: &Value) -> Result<Value> {
        let parent = self.task(peer, text(args, "task")?.trim())?;
        let message = message(args)?;
        if self.to_hand_over(&parent).is_some() {
            bail!("task {} is being handed to Antigravity (Claude's limit is used up); wait until it is done, then continue", parent.id);
        }
        let title = match args["title"].as_str().map(str::trim) {
            Some(t) if !t.is_empty() => t.chars().take(MAX_TITLE).collect(),
            _ => parent.title.clone(),
        };
        // A follow-up is a task like any other: same switch, key and limits.
        let _one_at_a_time = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        self.may_start(peer, parent.agent() != FALLBACK)?;
        // Closed on the Mac: bring the tab back and resume its conversation.
        let open = self.manager.list().into_iter().any(|s| s.id == parent.session);
        if !open {
            self.manager.reopen(&parent.session).map_err(|_| {
                anyhow!("the session for task {} is gone from this Mac (closed and forgotten); submit a new task", parent.id)
            })?;
        }
        self.manager.ensure(&parent.session)?;
        let status = self.wait_started(&parent.session);
        match status {
            Some(Status::Ready) => {}
            Some(Status::Busy | Status::Waiting) => {
                bail!("task {}'s session is still working; wait until its task is done, then continue", parent.id)
            }
            Some(Status::Exited) => bail!("the agent has stopped in task {}'s session; submit a new task", parent.id),
            _ => bail!("task {}'s session did not start on this Mac", parent.id),
        }
        let turn = self.users(&parent.session);
        self.manager.send(&parent.session, &message)?;
        let task = Task {
            id: random_id(),
            owner: peer.to_string(),
            session: parent.session.clone(),
            title,
            created_at: chrono::Utc::now().to_rfc3339(),
            turn,
            continues: Some(parent.id.clone()),
            // In Antigravity's session already: there it stays.
            agent: if parent.agent() == FALLBACK { Some(FALLBACK.into()) } else { parent.agent.clone() },
            fallback: None,
        };
        self.record(peer, &task)?;
        Ok(self.status(&task))
    }

    /// Close one of `peer`'s tasks because the agent says its work is done:
    /// its tab closes and the agent stops. All tasks in a `continue` chain share
    /// one session (two if Antigravity took over from Claude), so closing any
    /// of them closes the whole chain; the reply lists them. The conversation
    /// stays in the Mac's History, so the person (or a later `continue`) can
    /// still reopen it.
    ///
    /// Only the agent that submitted a task can close it, and only tabs the
    /// agent protocol started (in a folder under `work/`) are ever touched:
    /// the person's own tabs, and other agents' tasks, are not reachable.
    ///
    /// A task whose agent is mid-turn (running, or waiting for a permission
    /// answer on the Mac) is refused, unless `force` is set: then the turn is
    /// interrupted the way the stop button does it, and the tab closes once
    /// the agent has stopped (or after `STOP_WAIT`).
    fn close(&self, peer: &str, args: &Value) -> Result<Value> {
        let id = text(args, "task")?.trim();
        let force = args["force"].as_bool().unwrap_or(false);
        let _held = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        let tasks = self.load()?;
        let task = match tasks.iter().find(|t| t.id == id) {
            Some(t) if t.owner == peer => t.clone(),
            Some(_) => bail!("task {id} was not submitted by this agent; an agent can close only its own tasks"),
            None => bail!("no task {id} on this Mac; an agent can close only tasks it submitted"),
        };
        let (chain, sessions) = chain(&tasks, &task);
        let tabs: Vec<_> = self.manager.list().into_iter().filter(|s| sessions.contains(&s.id)).collect();
        if tabs.is_empty() {
            return Ok(json!({"task": task.id, "status": "closed", "closed": chain, "already": true}));
        }
        // Belt and braces: a task's tab always runs in its folder under `work/`.
        let work = self.dir.join("work");
        if tabs.iter().any(|t| !Path::new(&t.cwd).starts_with(&work)) {
            bail!("task {id}'s tab is not one the agent protocol started; not closing it");
        }
        if !force && tabs.iter().any(|t| matches!(t.status, Status::Busy | Status::Waiting | Status::Starting)) {
            bail!(
                "task {id}'s session is still working on a turn; wait until it is done, or close with force to stop that turn first"
            );
        }
        for tab in &tabs {
            if matches!(tab.status, Status::Busy | Status::Waiting) {
                self.manager.interrupt(&tab.id)?;
                let started = std::time::Instant::now();
                while started.elapsed() < STOP_WAIT {
                    let status = self.manager.list().into_iter().find(|s| s.id == tab.id).map(|s| s.status);
                    if !matches!(status, Some(Status::Busy | Status::Waiting)) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
            self.manager.close(&tab.id)?;
        }
        Ok(json!({"task": task.id, "status": "closed", "closed": chain}))
    }

    /// How many user messages the session has had.
    fn users(&self, session: &str) -> usize {
        let log = self.manager.chat_log(session).unwrap_or_default();
        log.iter().filter(|i| matches!(i, ChatItem::User { .. })).count()
    }

    fn record(&self, peer: &str, task: &Task) -> Result<()> {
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
        Ok(())
    }

    /// Only agents the person runs themselves: they say so in Settings, which
    /// neither an agent nor a paired phone can change.
    fn own_agents(&self) -> Result<()> {
        if !self.manager.settings().agent_tasks.own_agents {
            bail!(
                "this Mac doesn't take tasks from AI agents. Its owner can turn them on in Settings → Permissions → Tasks from AI agents, for agents they run themselves"
            );
        }
        Ok(())
    }

    /// Whether `peer` may start a task now. Anything that gives an agent's
    /// task to Claude (or Antigravity) must pass this first.
    fn may_start(&self, peer: &str, needs_claude_env: bool) -> Result<()> {
        self.own_agents()?;
        let (daily, concurrent) = self.manager.settings().agent_tasks.limits();
        let mine: Vec<Task> = self.load()?.into_iter().filter(|t| t.owner == peer).collect();
        let today = started_in_a_day(&mine, chrono::Utc::now());
        if today >= daily as usize {
            bail!("daily limit reached: this Mac takes {daily} tasks from one agent in 24 hours; try again later");
        }
        let open = self.manager.list();
        let working = |t: &&Task| {
            open.iter().any(|s| s.id == t.session && matches!(s.status, Status::Starting | Status::Busy | Status::Waiting))
        };
        // By session: the tasks of a `continue` chain share one, and one turn.
        let unfinished = mine.iter().filter(working).map(|t| &t.session).collect::<HashSet<_>>().len();
        if unfinished >= concurrent as usize {
            bail!(
                "{unfinished} of this agent's tasks are unfinished and this Mac allows {concurrent} at a time; wait for one to finish (it may be waiting for an approval on the Mac)"
            );
        }
        // Fails here, with the reason, rather than as a tab that didn't start.
        if needs_claude_env {
            self.manager.agent_task_env()?;
        }
        Ok(())
    }

    /// The task, if `peer` owns it. Someone else's reads as missing.
    fn task(&self, peer: &str, id: &str) -> Result<Task> {
        self.load()?.into_iter().find(|t| t.id == id && t.owner == peer).ok_or_else(|| anyhow!("no task {id}"))
    }

    fn status(&self, task: &Task) -> Value {
        let base = |status: &str| {
            let mut v = json!({"task": task.id, "title": task.title, "created_at": task.created_at, "status": status});
            if let Some(parent) = &task.continues {
                v["continues"] = json!(parent);
            }
            v["agent"] = json!(task.agent());
            if let Some(f) = &task.fallback {
                let resets = f.limit.resets_at.and_then(|t| chrono::DateTime::from_timestamp(t, 0));
                v["fallback"] = json!({"from": CLAUDE, "to": FALLBACK, "reason": f.limit.message});
                if let Some(t) = resets {
                    v["fallback"]["resets_at"] = json!(t.to_rfc3339());
                }
                if let Some(e) = &f.error {
                    v["fallback"]["error"] = json!(e);
                }
            }
            v
        };
        let Some(info) = self.manager.list().into_iter().find(|s| s.id == task.session) else {
            return base("closed");
        };
        // Not failed: Antigravity is about to take it over.
        if self.to_hand_over(task).is_some() {
            return base("running");
        }
        let log = self.manager.chat_log(&task.session).unwrap_or_default();
        let (state, mut result) = outcome(&log, task.turn, info.status);
        if let (Some(Fallback { error: Some(e), .. }), Some(said)) = (&task.fallback, &mut result) {
            said.push_str(&format!("\n\nAntigravity could not take over: {e}"));
        }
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

/// A task's state from its chat log: the end of its turn (the reply to the
/// session's `turn`th user message, from 0) decides it. `running`, `waiting`
/// (for a permission answer on the Mac), `done` or `failed`, with the reply
/// text once it ended.
fn outcome(log: &[ChatItem], turn: usize, status: Status) -> (&'static str, Option<String>) {
    let mut reply: Vec<String> = Vec::new();
    // Read back from a transcript, a limit is only its text: not a result.
    let ended = |reply: &[String]| {
        let limited = reply.last().is_some_and(|t| chat::is_limit_text(t));
        (if limited { "failed" } else { "done" }, Some(reply.join("\n\n")))
    };
    let mut users = 0;
    let start = log.iter().position(|i| {
        let user = matches!(i, ChatItem::User { .. });
        users += user as usize;
        user && users > turn
    });
    for item in start.map_or(&[][..], |s| &log[s + 1..]) {
        match item {
            ChatItem::Text { text } => reply.push(text.trim().to_string()),
            // The next turn began, so this one ended (a log read back from
            // Claude's transcript, after a restart, has no `Done`).
            ChatItem::User { .. } => return ended(&reply),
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
        // Idle after its prompt (`send` makes a session busy at once): the
        // turn ended, as in a tab restored after a restart, whose log has no
        // `Done`. Without this such tasks read as running forever.
        Status::Ready | Status::Stopped if start.is_some() => ended(&reply),
        Status::Exited => {
            ("failed", Some(last_notice(log).unwrap_or_else(|| "The agent stopped before finishing".into())))
        }
        _ => ("running", None),
    }
}

fn last_notice(log: &[ChatItem]) -> Option<String> {
    log.iter().rev().find_map(|i| match i {
        ChatItem::Notice { text } => Some(text.clone()),
        _ => None,
    })
}

/// The ids of the tasks in `task`'s `continue` chain, and its sessions: one,
/// and another for each time Antigravity took over from Claude.
fn chain(tasks: &[Task], task: &Task) -> (Vec<String>, Vec<String>) {
    let of = |t: &Task| {
        let mut s = vec![t.session.clone()];
        s.extend(t.fallback.as_ref().map(|f| f.from.clone()));
        s
    };
    let mut sessions = of(task);
    loop {
        let linked = tasks.iter().filter(|t| t.owner == task.owner).map(of);
        let more: Vec<String> = linked
            .filter(|s| s.iter().any(|x| sessions.contains(x)))
            .flatten()
            .filter(|x| !sessions.contains(x))
            .collect();
        if more.is_empty() {
            break;
        }
        sessions.extend(more);
    }
    let ids = tasks.iter().filter(|t| t.owner == task.owner && sessions.contains(&t.session));
    (ids.map(|t| t.id.clone()).collect(), sessions)
}

/// What the agent taking over from Claude is told: the task Claude was on
/// (the last message in `log`), and what was said and done before and since,
/// if anything was.
fn handover_message(log: &[ChatItem], limit: &str) -> String {
    let Some(at) = log.iter().rposition(|i| matches!(i, ChatItem::User { .. })) else { return String::new() };
    let ChatItem::User { text: task } = &log[at] else { return String::new() };
    let cut = |s: &str, n: usize| match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    };
    let lines = |items: &[ChatItem]| -> Vec<String> {
        let line = |i: &ChatItem| match i {
            ChatItem::User { text } => Some(format!("User: {text}")),
            ChatItem::Text { text } if text.trim() != limit.trim() => Some(format!("Claude: {text}")),
            ChatItem::ToolUse { name, input, .. } => Some(format!("Claude used {name}: {}", cut(&input.to_string(), 1000))),
            ChatItem::ToolResult { content, .. } => Some(format!("Result: {}", cut(content, 1000))),
            _ => None,
        };
        items.iter().filter_map(line).collect()
    };
    let (before, since) = (lines(&log[..at]), lines(&log[at + 1..]));
    if before.is_empty() && since.is_empty() {
        return task.clone();
    }
    let mut so_far = before;
    so_far.push("User: (the task above)".into());
    so_far.extend(since);
    let mut so_far = so_far.join("\n\n");
    if so_far.len() > MAX_HANDOVER {
        let from = (so_far.len() - MAX_HANDOVER..).find(|&i| so_far.is_char_boundary(i)).unwrap_or(0);
        so_far = format!("…{}", &so_far[from..]);
    }
    format!(
        "{task}\n\n<handover>\nClaude Code was working on this and reached its usage limit, so you are taking over, in \
         the same folder. Check what is already done before doing it again, then finish the task. The conversation so \
         far:\n\n{so_far}\n</handover>"
    )
}

/// The prompt, with the context (if any) after it.
fn message(args: &Value) -> Result<String> {
    let prompt = text(args, "prompt")?.trim();
    let context = args["context"].as_str().unwrap_or_default().trim();
    if prompt.is_empty() {
        bail!("`title` and `prompt` must not be empty");
    }
    if prompt.len() + context.len() > MAX_TEXT {
        bail!("`prompt` and `context` are too long (at most {} KB together)", MAX_TEXT >> 10);
    }
    Ok(match context.is_empty() {
        true => prompt.to_string(),
        false => format!("{prompt}\n\n<context>\n{context}\n</context>"),
    })
}

/// Tasks started in the 24 hours before `now`. One whose time can't be read counts.
fn started_in_a_day(tasks: &[Task], now: chrono::DateTime<chrono::Utc>) -> usize {
    tasks
        .iter()
        .filter(|t| {
            chrono::DateTime::parse_from_rfc3339(&t.created_at)
                .map_or(true, |at| now.signed_duration_since(at) < chrono::Duration::hours(24))
        })
        .count()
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

    fn outcome0(log: &[ChatItem], status: Status) -> (&'static str, Option<String>) {
        outcome(log, 0, status)
    }

    #[test]
    fn a_follow_up_reads_its_own_turn() {
        let user = |t: &str| ChatItem::User { text: t.into() };
        let said = |t: &str| ChatItem::Text { text: t.into() };
        let log = [user("one"), said("first"), done("a"), user("two"), said("second"), done("b")];
        assert_eq!(outcome(&log, 0, Status::Ready), ("done", Some("first".into())));
        assert_eq!(outcome(&log, 1, Status::Ready), ("done", Some("second".into())));
        assert_eq!(outcome(&log[..4], 1, Status::Busy), ("running", None));
    }

    #[test]
    fn a_restored_log_without_done_still_ends_its_turns() {
        // Read back from Claude's transcript after a restart: no `Done` items.
        let user = |t: &str| ChatItem::User { text: t.into() };
        let said = |t: &str| ChatItem::Text { text: t.into() };
        let log = [user("one"), said("first"), user("two"), said("second")];
        assert_eq!(outcome(&log, 0, Status::Busy), ("done", Some("first".into())));
        assert_eq!(outcome(&log, 1, Status::Stopped), ("done", Some("second".into())));
        assert_eq!(outcome(&log, 1, Status::Ready), ("done", Some("second".into())));
        // Still mid-turn while the session is busy.
        assert_eq!(outcome(&log, 1, Status::Busy), ("running", None));
        // No such turn yet: not done.
        assert_eq!(outcome(&log, 2, Status::Ready), ("running", None));
    }

    #[test]
    fn a_restored_limit_message_is_not_a_result() {
        let log = [
            ChatItem::User { text: "one".into() },
            ChatItem::Text { text: "You've hit your session limit · resets 3pm (America/Chicago)".into() },
        ];
        assert_eq!(outcome(&log, 0, Status::Stopped).0, "failed");
    }

    #[test]
    fn a_handover_says_what_claude_did() {
        let user = |t: &str| ChatItem::User { text: t.into() };
        let said = |t: &str| ChatItem::Text { text: t.into() };
        // Nothing done yet: just the task.
        assert_eq!(handover_message(&[user("do it"), said("LIMIT")], "LIMIT"), "do it");
        let log = [user("one"), said("first"), user("two"), said("half of it"), said("LIMIT")];
        let m = handover_message(&log, "LIMIT");
        assert!(m.starts_with("two\n\n<handover>"), "{m}");
        assert!(m.contains("User: one\n\nClaude: first") && m.contains("Claude: half of it"), "{m}");
        assert!(!m.contains("LIMIT"), "{m}");
        // Long conversations keep their end, cut between characters.
        let long = handover_message(&[user("one"), said(&"é".repeat(MAX_HANDOVER)), user("two")], "LIMIT");
        assert!(long.len() < MAX_HANDOVER + 1000);
    }

    #[test]
    fn old_task_records_still_load() {
        let t: Task = serde_json::from_str(r#"{"id":"a","owner":"o","session":"s","title":"t","created_at":""}"#).unwrap();
        assert_eq!((t.agent(), t.fallback.is_none()), (CLAUDE, true));
    }

    #[test]
    fn the_daily_cap_counts_the_last_24_hours() {
        let now = chrono::Utc::now();
        let task = |created_at: String| Task {
            id: "t".into(),
            owner: "a".into(),
            session: "s".into(),
            title: "x".into(),
            created_at,
            turn: 0,
            continues: None,
            agent: None,
            fallback: None,
        };
        let ago = |h: i64| task((now - chrono::Duration::hours(h)).to_rfc3339());
        assert_eq!(started_in_a_day(&[ago(0), ago(23), ago(25), ago(300)], now), 2);
        // An unreadable time, or a clock set back, doesn't free up the limit.
        assert_eq!(started_in_a_day(&[task("?".into()), ago(-5)], now), 2);
    }

    #[test]
    fn the_first_turn_decides_a_task() {
        let user = ChatItem::User { text: "do it".into() };
        let said = ChatItem::Text { text: "the answer".into() };
        assert_eq!(outcome0(&[], Status::Busy), ("running", None));
        assert_eq!(outcome0(&[user.clone()], Status::Waiting), ("waiting", None));
        assert_eq!(
            outcome0(&[user.clone(), said.clone(), done("ok")], Status::Ready),
            ("done", Some("the answer".into()))
        );
        // No text: Claude's own summary.
        assert_eq!(outcome0(&[user.clone(), done("ok")], Status::Ready), ("done", Some("ok".into())));
        // A text before the prompt (a notice, say) isn't the reply.
        assert_eq!(outcome0(&[said, user, done("x")], Status::Ready), ("done", Some("x".into())));
    }
}
