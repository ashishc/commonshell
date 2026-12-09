//! Desktop side of the agent protocol (`commonshell/agent/1`): an AI agent
//! (Muse, say) paired with this Mac hands it tasks and owns their full
//! lifecycle over the same iroh endpoint as phones (same encryption, relays
//! and hole punching). A relay may carry the traffic; it can't read it.
//!
//! The rules (`cs_session::tasks`), all enforced here on the Mac:
//! - no agent can pair and no task is taken until the person has said, in
//!   Settings, that they run every agent they pair themselves;
//! - a task asks once, when it is taken, then works without asking for each
//!   command; G4–G5 (shared state, destructive, spending) still ask unless
//!   the Mac is in Yolo ("Allow everything");
//! - tasks run on an API key unless the person chose their Claude login;
//! - each agent has a limit on unfinished tasks, and a daily cap if the person
//!   turns one on (off by default).
//!
//! An agent is not a device: it pairs with the same one-time code as a phone
//! but only on this protocol, and is kept in `sync/agents.json`, never in the
//! device registry. Sync, sessions and teams refuse it. Here it may only
//! (see `AGENT_COMMANDS`):
//! - `pair {token, name}`: pair with a code from Settings → Phone;
//! - `submit {title, prompt, context, agent?}`: start a task; each runs as a
//!   new chat tab ("Muse: <title>") in its own empty folder, so the person
//!   sees it and answers its permission prompts on the Mac as usual;
//! - `continue {task, prompt, context, title?}`: a follow-up in the same agent
//!   session (same tab, same conversation) as one of its own tasks, as a new
//!   task; a closed tab is reopened and its conversation resumed;
//! - `status {task}`: a task's status, live progress/waiting details, and full
//!   result (even after the task is closed);
//! - `tasks {status?, include_result?}`: its own tasks (optionally filtered);
//! - `close {task, force?}`: close one of its own tasks and its follow-up chain
//!   (see `close`);
//! - `reopen {task}`: reopen one of its own closed tasks from Recent without
//!   sending a new prompt;
//! - `reassign {task, agent?, owner?, prompt?, context?, force?}`: move one of
//!   its own tasks to a different coding agent (`auto|claude|antigravity`) in
//!   the same folder, and/or transfer chain ownership to another paired agent.
//! - `files {path?}`, `download {path, offset?, sha256?}`: list and download
//!   files the person granted it (see `crate::agent_access`), in SHA-256
//!   checked chunks over this link;
//! - `exec {script, args?, wait?}` / `exec {command, wait?}`, `exec_status
//!   {run, wait?}`: run a script the person granted it, or ask to run any other
//!   command, which the person approves on the Mac/phone first; dangerous
//!   commands are refused. Every download, run and refusal is in
//!   `agents/audit.jsonl`.
//! - `prompts {task?}`: the open permission prompts of its own tasks, with the
//!   grade the Mac computes, the input's SHA-256, and whether it may allow each.
//! - `answer_prompt {task, request_id?, decision, input_sha256?}`: answer (`allow`
//!   or `deny`, once) a permission prompt of one of its own tasks. Deny always;
//!   allow only if the person granted `approve_prompts` in `agents/access.json`,
//!   up to its `approve_up_to` (G4 at most). Never for the session, never learned
//!   trust; see `answer_prompt` for the limits.
//!
//! Work distribution & fallback:
//! - `agent: "claude"` or `agent: "antigravity"` explicitly selects that engine.
//! - `agent` omitted or `"auto"` evaluates `cs_session::tasks::decide_route`
//!   against `Settings::agent_tasks.routing` (active Claude cooldown, proactive
//!   5-hour / 7-day `/usage` quota thresholds, routine/heavy vs Claude-strength
//!   workload patterns, and parallel task splitting).
//! - Whenever an `auto` task starts on Claude and Claude's usage limit ends its
//!   turn, Antigravity takes the task over in a new tab in the same folder
//!   (see `hand_over`), preserving the conversation handover.
//!
//! The Mac never closes an agent's task on its own, not when it is done and
//! not when a follow-up chain looks finished: the agent decides, and closes it.
//! Closed tasks stay in the Mac's Recent/History list and can be reopened.
//!
//! Frames as on the session protocol (`crate::read_frame`): requests
//! `{"id", "name", "args"}`, replies `{"id", "ok", "value" | "error"}`. No
//! events are pushed: nothing about other sessions reaches an agent.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cs_session::chat::{self, ClaudeQuota, Limit};
use cs_session::tasks::{
    AgentRouting, Billing, RouteDecision, RouteInput, RouteReason, RoutingStrategy, decide_route,
};
use cs_session::{ChatItem, Decision, Manager, Status, grade};
use cs_sync::Trust;
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent_access::{self as access, AccessFile, Audit, Grant, Run, Runs};
use crate::{read_frame, write_frame};

/// Everything an agent may ask. Anything else is refused.
pub const AGENT_COMMANDS: &[&str] = &[
    "pair",
    "submit",
    "continue",
    "status",
    "tasks",
    "close",
    "reopen",
    "reassign",
    "files",
    "download",
    "exec",
    "exec_status",
    "answer_prompt",
    "prompts",
];

const MAX_TITLE: usize = 120;
const MAX_TEXT: usize = 256 << 10;
/// Tasks kept per agent; the oldest records go first (their tabs stay).
const MAX_TASKS: usize = 500;
/// How long a reopened or restored tab may take to start before a follow-up.
const START_WAIT: Duration = Duration::from_secs(60);
/// How long a forced close/reassign waits for an interrupted turn to stop.
const STOP_WAIT: Duration = Duration::from_secs(10);
/// How often to look for tasks that Claude's limit stopped.
const LIMIT_CHECK: Duration = Duration::from_secs(1);
/// How much of an earlier conversation a handover or reassignment includes.
const MAX_HANDOVER: usize = 60 << 10;
/// Timeout for the zero-token `claude -p "/usage"` quota probe.
const QUOTA_PROBE_TIMEOUT: Duration = Duration::from_secs(8);

const CLAUDE: &str = cs_session::engines::CLAUDE;
/// The agent that takes over when Claude's limit is used up (or proactively routed).
const FALLBACK: &str = "antigravity";

/// SHA-256 of a file by (path, size, mtime).
type HashCache = std::collections::HashMap<(PathBuf, u64, u64), String>;
type QuotaCache = Arc<StdMutex<Option<(Instant, Option<ClaudeQuota>)>>>;

#[derive(Clone)]
pub struct AgentServer {
    manager: Manager,
    trust: Trust,
    /// `tasks.json`, and a folder per task under `work/`.
    dir: PathBuf,
    tasks: Arc<StdMutex<()>>,
    /// Held while a task starts, so two submits at once can't both fit under a limit.
    starting: Arc<StdMutex<()>>,
    /// Held while a task moves to another tab, reopens, reassigns, or closes: never two at once.
    moving: Arc<StdMutex<()>>,
    /// `agents/audit.jsonl`: every download, run and refusal.
    audit: Audit,
    /// Script runs (`agents/runs/`).
    runs: Runs,
    hashes: Arc<StdMutex<HashCache>>,
    /// Cached result of `claude -p "/usage"` for proactive quota-aware routing.
    quota_cache: QuotaCache,
    /// Latest known Claude plan-limit reset timestamp (Unix seconds).
    cooldown_until: Arc<StdMutex<Option<i64>>>,
}

impl std::fmt::Debug for AgentServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentServer").field("dir", &self.dir).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Task {
    id: String,
    /// The agent's key: only it can see and manage this task.
    owner: String,
    session: String,
    title: String,
    created_at: String,
    /// Which user message of the session this task is (0 for a submitted
    /// task); its reply is the task's result.
    #[serde(default)]
    turn: usize,
    /// The task this one follows up, in the same chain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    continues: Option<String>,
    /// The only agent that may do it. `None`: Claude, then `FALLBACK` if
    /// Claude's limit is used up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    /// Claude's limit stopped it, and `FALLBACK` took over (or could not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback: Option<Fallback>,
    /// Earlier sessions this task ran in (e.g. before `reassign`), so `close`
    /// still closes every tab in the chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    previous_sessions: Vec<String>,
    /// When the task was closed (RFC 3339), if closed via the agent protocol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    closed_at: Option<String>,
    /// Outcome observed before closing (`"done"` or `"failed"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_outcome: Option<String>,
    /// Full result text snapshotted before closing so closed tasks keep
    /// readable results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_result: Option<String>,
    /// Why the work-distribution rule selected the initial agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    routing: Option<RouteDecision>,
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
    /// empty) and always runs them as chats (`cs_session::tasks`).
    pub fn new(manager: Manager, trust: Trust) -> Result<Self> {
        let dir = manager.agent_tasks_dir();
        let work = dir.join("work");
        std::fs::create_dir_all(&work)?;
        manager.trust_folder(&work.to_string_lossy())?;
        let this = Self {
            manager,
            trust,
            tasks: Arc::default(),
            starting: Arc::default(),
            moving: Arc::default(),
            audit: Audit::new(dir.join("audit.jsonl")),
            runs: Runs::new(dir.join("runs")),
            hashes: Arc::default(),
            quota_cache: Arc::default(),
            cooldown_until: Arc::default(),
            dir,
        };
        // Seed cooldown from any unexpired fallback limit in tasks.json.
        if let Ok(existing) = this.load() {
            let max_reset = existing
                .iter()
                .filter_map(|t| t.fallback.as_ref().and_then(|f| f.limit.resets_at))
                .max();
            if let Some(ts) = max_reset {
                this.note_cooldown(ts);
            }
        }
        this.spawn_limit_watcher();
        Ok(this)
    }

    fn note_cooldown(&self, resets_at: i64) {
        let mut guard = self.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none_or(|cur| resets_at > cur) {
            *guard = Some(resets_at);
        }
    }

    /// Latest known Claude cooldown reset timestamp across memory and live sessions.
    fn claude_cooldown_until(&self) -> Option<i64> {
        let cached = *self.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
        let live = self.manager.claude_limit_resets_at();
        match (cached, live) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// Cached Claude subscription quota probe (zero model tokens; only when
    /// using ClaudeLogin billing and proactive routing is enabled).
    fn cached_claude_quota(&self, routing: &AgentRouting) -> Option<ClaudeQuota> {
        let ttl = Duration::from_secs(routing.quota_cache_secs);
        if !ttl.is_zero() {
            let guard = self.quota_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, ref q)) = *guard
                && at.elapsed() < ttl
            {
                return q.clone();
            }
        }
        let fresh = self.manager.probe_claude_quota(QUOTA_PROBE_TIMEOUT);
        let mut guard = self.quota_cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some((Instant::now(), fresh.clone()));
        fresh
    }

    /// Count active (Starting / Busy / Waiting) agent-task sessions per engine.
    fn active_agent_counts(&self) -> (usize, usize) {
        let work = self.dir.join("work");
        let mut claude = 0usize;
        let mut agy = 0usize;
        for s in self.manager.list() {
            if !Path::new(&s.cwd).starts_with(&work) {
                continue;
            }
            if !matches!(s.status, Status::Starting | Status::Busy | Status::Waiting) {
                continue;
            }
            match s.engine.as_deref() {
                Some(FALLBACK) => agy += 1,
                None | Some(CLAUDE) => claude += 1,
                _ => {}
            }
        }
        (claude, agy)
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
        let (quota_cache, cooldown_until) =
            (Arc::downgrade(&self.quota_cache), Arc::downgrade(&self.cooldown_until));
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(LIMIT_CHECK);
                // The server is gone.
                let (Some(tasks), Some(starting), Some(moving), Some(quota_cache), Some(cooldown_until)) = (
                    tasks.upgrade(),
                    starting.upgrade(),
                    moving.upgrade(),
                    quota_cache.upgrade(),
                    cooldown_until.upgrade(),
                ) else {
                    return;
                };
                let limited = manager.limited();
                if limited.is_empty() {
                    continue;
                }
                let this = Self {
                    manager: manager.clone(),
                    trust: trust.clone(),
                    audit: Audit::new(dir.join("audit.jsonl")),
                    runs: Runs::new(dir.join("runs")),
                    hashes: Arc::default(),
                    dir: dir.clone(),
                    tasks,
                    starting,
                    moving,
                    quota_cache,
                    cooldown_until,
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
            "reopen" => this.reopen(&peer, &args),
            "reassign" => this.reassign(&peer, &args),
            "tasks" => this.list_tasks(&peer, &args),
            "files" => this.files(&peer, &args),
            "download" => this.download(&peer, &args),
            "exec" => this.exec(&peer, &args),
            "exec_status" => this.exec_status(&peer, &args),
            "answer_prompt" => this.answer_prompt(&peer, &args),
            "prompts" => this.prompts(&peer, &args),
            other => bail!("`{other}` is not available to an agent"),
        })
        .await?
    }

    fn list_tasks(&self, peer: &str, args: &Value) -> Result<Value> {
        let filter = match args["status"].as_str().map(str::trim) {
            None | Some("" | "all") => None,
            Some(s @ ("open" | "running" | "waiting" | "done" | "failed" | "closed")) => Some(s),
            Some(other) => bail!("unknown status filter `{other}`: use all, open, running, waiting, done, failed, or closed"),
        };
        let include_result = args["include_result"].as_bool().unwrap_or(true);
        let mut out = Vec::new();
        for t in self.load()?.into_iter().filter(|t| t.owner == peer) {
            let mut s = self.status(&t);
            let keep = match filter {
                None => true,
                Some("open") => s["status"].as_str() != Some("closed"),
                Some(want) => s["status"].as_str() == Some(want),
            };
            if !keep {
                continue;
            }
            if !include_result && let Some(obj) = s.as_object_mut() {
                obj.remove("result");
            }
            out.push(s);
        }
        Ok(json!({ "tasks": out }))
    }

    fn submit(&self, peer: &str, args: &Value) -> Result<Value> {
        self.submit_task(peer, args, false)
    }

    /// [`Self::submit`]; a `careful` task's tab asks the person for every
    /// request but reads, Yolo included (marked before the tab starts).
    fn submit_task(&self, peer: &str, args: &Value, careful: bool) -> Result<Value> {
        let title = text(args, "title")?.trim();
        if title.is_empty() {
            bail!("`title` and `prompt` must not be empty");
        }
        let message = message(args)?;
        let requested_agent = parse_agent_arg(&args["agent"])?;
        let _one_at_a_time = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        self.may_start_limits(peer)?;

        let settings = self.manager.settings();
        let routing_policy = &settings.agent_tasks.routing;
        let quota = if requested_agent.is_none()
            && routing_policy.strategy != RoutingStrategy::FallbackOnly
            && settings.agent_tasks.billing == Billing::ClaudeLogin
        {
            self.cached_claude_quota(routing_policy)
        } else {
            None
        };
        let (active_claude, active_antigravity) = self.active_agent_counts();
        let mut decision = decide_route(
            &RouteInput {
                requested_agent: requested_agent.as_deref(),
                title,
                prompt: &message,
                now_unix: chrono::Utc::now().timestamp(),
                claude_cooldown_until: self.claude_cooldown_until(),
                quota: quota.as_ref(),
                active_claude,
                active_antigravity,
            },
            routing_policy,
        );

        let title: String = title.chars().take(MAX_TITLE).collect();
        let id = random_id();
        let folder = self.dir.join("work").join(&id);
        let name = self.tab_name(peer, &title);
        if careful {
            std::fs::create_dir_all(&folder)?;
            cs_session::tasks::mark_careful(&folder)?;
        }

        let (session, effective_agent) = if decision.agent == FALLBACK {
            std::fs::create_dir_all(&folder)?;
            match self.start_fallback(&folder.to_string_lossy(), &name) {
                Ok(session) => {
                    self.first_message(&session, &message)?;
                    (session, Some(FALLBACK.to_string()))
                }
                Err(e) if requested_agent.is_some() || decision.reason == RouteReason::ClaudeCooldown => {
                    return Err(e);
                }
                Err(e) => {
                    // Proactive auto-route couldn't launch Antigravity: degrade gracefully to Claude.
                    self.manager.agent_task_env()?;
                    decision = RouteDecision {
                        agent: CLAUDE.to_string(),
                        reason: RouteReason::DefaultClaude,
                        detail: format!(
                            "proactive route to Antigravity ({:?}) unavailable ({e:#}); fell back to Claude",
                            decision.reason
                        ),
                    };
                    (self.start_engine_session(&folder, &name, None, &message)?, None)
                }
            }
        } else {
            // Fails here, with the reason, rather than as a tab that didn't start.
            self.manager.agent_task_env()?;
            std::fs::create_dir_all(&folder)?;
            let session = self.start_engine_session(&folder, &name, None, &message)?;
            // Keep `agent: None` for auto-routed Claude tasks so reactive fallback stays armed;
            // keep `Some("claude")` if the caller explicitly locked it to Claude.
            (session, requested_agent)
        };

        let task = Task {
            id,
            owner: peer.to_string(),
            session,
            title,
            created_at: chrono::Utc::now().to_rfc3339(),
            turn: 0,
            continues: None,
            agent: effective_agent,
            fallback: None,
            previous_sessions: Vec::new(),
            closed_at: None,
            last_outcome: None,
            last_result: None,
            routing: Some(decision),
        };
        self.record(peer, &task)?;
        Ok(self.status(&task))
    }

    /// Start a new Claude or Antigravity tab in `folder` and send its first message.
    fn start_engine_session(&self, folder: &Path, name: &str, agent: Option<&str>, message: &str) -> Result<String> {
        match agent {
            Some(FALLBACK) => {
                let session = self.start_fallback(&folder.to_string_lossy(), name)?;
                self.first_message(&session, message)?;
                Ok(session)
            }
            _ => {
                let session = self.manager.create(Some(folder.to_string_lossy().into_owned()))?.id;
                let started = (|| {
                    self.manager.rename(&session, name)?;
                    self.manager.send(&session, message)
                })();
                if let Err(e) = started {
                    let _ = self.manager.close(&session);
                    return Err(e);
                }
                Ok(session)
            }
        }
    }

    /// What a task's tab is called: the agent it is for, and its title.
    fn tab_name(&self, peer: &str, title: &str) -> String {
        let agent = self.trust.agents().into_iter().find(|a| a.id == peer).map_or("Agent".into(), |a| a.name);
        format!("{agent}: {title}")
    }

    /// Belt-and-braces isolation: every tab touched by the agent protocol MUST
    /// live under `<data_dir>/agents/work/`, never in the person's own folders.
    fn verify_agent_workspace(&self, cwd: &str, id: &str) -> Result<()> {
        let work = self.dir.join("work");
        let work_canon = std::fs::canonicalize(&work).unwrap_or_else(|_| work.clone());
        let cwd_path = Path::new(cwd);
        let cwd_canon = std::fs::canonicalize(cwd_path).unwrap_or_else(|_| cwd_path.to_path_buf());
        if !cwd_canon.starts_with(&work_canon) || cwd_canon == work_canon {
            bail!("task {id}'s tab is not one the agent protocol started; refusing to touch it");
        }
        Ok(())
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
        let started = Instant::now();
        loop {
            let status = self.manager.list().into_iter().find(|s| s.id == session).map(|s| s.status);
            match status {
                Some(Status::Starting | Status::Stopped) if started.elapsed() < START_WAIT => {
                    std::thread::sleep(Duration::from_millis(200))
                }
                other => return other,
            }
        }
    }

    /// Interrupt a busy/waiting tab and wait up to `STOP_WAIT` for its turn to end.
    fn stop_turn(&self, session: &str) -> Result<()> {
        self.manager.interrupt(session)?;
        let started = std::time::Instant::now();
        while started.elapsed() < STOP_WAIT {
            let status = self.manager.list().into_iter().find(|s| s.id == session).map(|s| s.status);
            if !matches!(status, Some(Status::Busy | Status::Waiting)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        Ok(())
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
        if let Some(resets_at) = limit.resets_at {
            self.note_cooldown(resets_at);
        }
        let Some(tab) = self.manager.list().into_iter().find(|s| s.id == task.session) else {
            return Ok(());
        };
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
            bail!(
                "task {} is being handed to Antigravity (Claude's limit is used up); wait until it is done, then continue",
                parent.id
            );
        }
        let title = match args["title"].as_str().map(str::trim) {
            Some(t) if !t.is_empty() => t.chars().take(MAX_TITLE).collect(),
            _ => parent.title.clone(),
        };
        // A follow-up is a task like any other: same switch, key and limits.
        let _one_at_a_time = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        self.may_start_limits(peer)?;
        if parent.agent() == CLAUDE {
            self.manager.agent_task_env()?;
        }
        // Closed on the Mac: bring the tab back and resume its conversation.
        let open_tab = self.manager.list().into_iter().find(|s| s.id == parent.session);
        if let Some(tab) = &open_tab {
            self.verify_agent_workspace(&tab.cwd, &parent.id)?;
        } else {
            let cwd = self.manager.recent_cwd(&parent.session).ok_or_else(|| {
                anyhow!("the session for task {} is gone from this Mac (closed and forgotten); submit a new task", parent.id)
            })?;
            self.verify_agent_workspace(&cwd, &parent.id)?;
            self.manager.reopen(&parent.session).map_err(|_| {
                anyhow!(
                    "the session for task {} is gone from this Mac (closed and forgotten); submit a new task",
                    parent.id
                )
            })?;
        }
        self.manager.ensure(&parent.session)?;
        let status = self.wait_started(&parent.session);
        match status {
            Some(Status::Ready) => {}
            Some(Status::Busy | Status::Waiting) => {
                bail!("task {}'s session is still working; wait until its task is done, then continue", parent.id)
            }
            Some(Status::Exited) => {
                bail!("the agent has stopped in task {}'s session; submit a new task", parent.id)
            }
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
            previous_sessions: Vec::new(),
            closed_at: None,
            last_outcome: None,
            last_result: None,
            routing: None,
        };
        self.record(peer, &task)?;
        Ok(self.status(&task))
    }

    /// Close one of `peer`'s tasks because the agent says its work is done:
    /// its tab closes and the agent stops. All tasks in a `continue` chain
    /// (including follow-ups, Antigravity fallbacks, and reassigned sessions)
    /// close together; the reply lists them. The conversation stays in the
    /// Mac's History/Recent so the person or a later `reopen`/`continue` can
    /// restore it, and each task's full result stays readable via `status`.
    ///
    /// Only the agent that owns a task can close it, and only tabs the agent
    /// protocol started (in a folder under `work/`) are ever touched: the
    /// person's own tabs, and other agents' tasks, are not reachable.
    ///
    /// A task whose agent is mid-turn (running, or waiting for a permission
    /// answer on the Mac) is refused, unless `force` is set: then the turn is
    /// interrupted the way the stop button does it, and the tab closes once
    /// it has stopped (or after `STOP_WAIT`).
    fn close(&self, peer: &str, args: &Value) -> Result<Value> {
        let id = text(args, "task")?.trim();
        let force = args["force"].as_bool().unwrap_or(false);
        let _held = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        let mut tasks = self.load()?;
        let task = self.owned_task_for_mutation(&tasks, peer, id, "close")?;
        let (chain_ids, sessions) = chain(&tasks, &task);
        let tabs: Vec<_> = self.manager.list().into_iter().filter(|s| sessions.contains(&s.id)).collect();
        if tabs.is_empty() {
            return Ok(json!({"task": task.id, "status": "closed", "closed": chain_ids, "already": true}));
        }
        // Belt and braces: every tab in the chain MUST live under `agents/work/`.
        for tab in &tabs {
            self.verify_agent_workspace(&tab.cwd, id)?;
        }
        if !force && tabs.iter().any(|t| matches!(t.status, Status::Busy | Status::Waiting | Status::Starting)) {
            bail!(
                "task {id}'s session is still working on a turn; wait until it is done, or close with force to stop that turn first"
            );
        }
        // Snapshot outcomes & full results before closing so closed tasks
        // retain their full results even when transcripts aren't on disk.
        let now = chrono::Utc::now().to_rfc3339();
        {
            let _tasks_lock = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            tasks = self.load()?;
            for t in tasks.iter_mut().filter(|t| t.owner == peer && chain_ids.contains(&t.id)) {
                if let Some(info) = tabs.iter().find(|s| s.id == t.session) {
                    let log = self.manager.chat_log(&t.session).unwrap_or_default();
                    let (state, mut res) = outcome(&log, t.turn, info.status);
                    if let (Some(Fallback { error: Some(e), .. }), Some(said)) = (&t.fallback, &mut res) {
                        said.push_str(&format!("\n\nAntigravity could not take over: {e}"));
                    }
                    if matches!(state, "done" | "failed") {
                        t.last_outcome = Some(state.to_string());
                        if let Some(r) = res {
                            t.last_result = Some(r);
                        }
                    } else if force {
                        // Capture any partial output before killing a running turn.
                        let (partial, _) = live_progress(&log, t.turn);
                        if t.last_outcome.is_none() {
                            t.last_outcome = Some("killed".into());
                        }
                        if t.last_result.is_none() && let Some(p) = partial {
                            t.last_result = Some(p);
                        }
                    }
                }
                t.closed_at = Some(now.clone());
            }
            self.save(&tasks)?;
        }
        for tab in &tabs {
            if matches!(tab.status, Status::Busy | Status::Waiting) {
                self.stop_turn(&tab.id)?;
            }
            self.manager.close(&tab.id)?;
        }
        Ok(json!({"task": task.id, "status": "closed", "closed": chain_ids}))
    }

    /// Reopen one of `peer`'s closed tasks from the Mac's Recent/History list
    /// without sending a new prompt. Only touches sessions owned by `peer` and
    /// located under `agents/work/`.
    fn reopen(&self, peer: &str, args: &Value) -> Result<Value> {
        let id = text(args, "task")?.trim();
        let _held = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        let tasks = self.load()?;
        let task = self.owned_task_for_mutation(&tasks, peer, id, "reopen")?;
        self.own_agents()?;
        if let Some(tab) = self.manager.list().into_iter().find(|s| s.id == task.session) {
            self.verify_agent_workspace(&tab.cwd, id)?;
            let mut value = self.status(&task);
            value["already"] = json!(true);
            return Ok(value);
        }
        if task.agent() != FALLBACK {
            self.manager.agent_task_env()?;
        }
        let cwd = self.manager.recent_cwd(&task.session).ok_or_else(|| {
            anyhow!("the session for task {} is gone from this Mac (closed and forgotten); cannot reopen", task.id)
        })?;
        self.verify_agent_workspace(&cwd, id)?;
        self.manager.reopen(&task.session)?;
        self.manager.ensure(&task.session)?;
        let _ = self.wait_started(&task.session);
        let updated = {
            let _tasks_lock = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            let mut tasks = self.load()?;
            for t in tasks.iter_mut().filter(|t| t.owner == peer && t.session == task.session) {
                t.closed_at = None;
            }
            self.save(&tasks)?;
            tasks.into_iter().find(|t| t.id == task.id).unwrap_or(task)
        };
        let mut value = self.status(&updated);
        value["reopened"] = json!(true);
        Ok(value)
    }

    /// Reassign one of `peer`'s tasks to another coding agent on the Mac
    /// (`agent: "auto" | "claude" | "antigravity"`) and/or transfer chain
    /// ownership to another paired agent (`owner: "<paired agent peer id>"`).
    ///
    /// Engine reassignment starts a new tab in the task's same `agents/work/`
    /// folder with a conversation handover (and optional new prompt), keeping
    /// the earlier session tracked in `previous_sessions` so `close` still
    /// closes every tab in the chain (never auto-closing tabs on its own).
    fn reassign(&self, peer: &str, args: &Value) -> Result<Value> {
        let id = text(args, "task")?.trim();
        let force = args["force"].as_bool().unwrap_or(false);
        let has_agent = args["agent"].as_str().is_some_and(|s| !s.trim().is_empty());
        let new_agent = if has_agent { Some(parse_agent_arg(&args["agent"])?) } else { None };
        let new_owner = args["owner"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if new_agent.is_none() && new_owner.is_none() {
            bail!("reassign requires `agent` (auto|claude|antigravity) and/or `owner` (a paired agent ID)");
        }
        if let Some(target_owner) = &new_owner
            && !self.trust.is_agent(target_owner)
        {
            bail!("target owner {target_owner} is not a paired agent on this Mac");
        }
        let extra_prompt = match args["prompt"].as_str().map(str::trim) {
            Some(p) if !p.is_empty() => {
                let ctx = args["context"].as_str().unwrap_or_default().trim();
                if p.len() + ctx.len() > MAX_TEXT {
                    bail!("`prompt` and `context` are too long (at most {} KB together)", MAX_TEXT >> 10);
                }
                Some(if ctx.is_empty() {
                    p.to_string()
                } else {
                    format!("{p}\n\n<context>\n{ctx}\n</context>")
                })
            }
            _ => None,
        };

        let _one_at_a_time = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        let tasks = self.load()?;
        let mut task = self.owned_task_for_mutation(&tasks, peer, id, "reassign")?;
        let (chain_ids, chain_sessions) = chain(&tasks, &task);
        let chain_tabs: Vec<_> = self.manager.list().into_iter().filter(|s| chain_sessions.contains(&s.id)).collect();
        // Belt-and-braces: verify EVERY tab (open or in Recent) in this chain
        // belongs strictly to `agents/work/` before any `--agent` or `--owner`
        // mutation, and never alter a running/waiting chain without `force`.
        for tab in &chain_tabs {
            self.verify_agent_workspace(&tab.cwd, id)?;
        }
        for sid in &chain_sessions {
            if !chain_tabs.iter().any(|t| &t.id == sid)
                && let Some(cwd) = self.manager.recent_cwd(sid)
            {
                self.verify_agent_workspace(&cwd, id)?;
            }
        }
        if !force && chain_tabs.iter().any(|t| matches!(t.status, Status::Busy | Status::Waiting | Status::Starting)) {
            bail!(
                "task {id}'s session is still working on a turn; wait until it is done, or reassign with force to stop that turn first"
            );
        }
        let mut reassigned_from: Option<Value> = None;

        // 1. Optional coding-engine reassignment (claude <-> antigravity / auto).
        if let Some(target_agent) = new_agent {
            self.may_start_limits(peer)?;
            if target_agent.as_deref() != Some(FALLBACK) {
                self.manager.agent_task_env()?;
            }
            let open_tab = chain_tabs.iter().find(|s| s.id == task.session);
            let (folder, log) = if let Some(tab) = open_tab {
                if matches!(tab.status, Status::Busy | Status::Waiting) {
                    self.stop_turn(&tab.id)?;
                }
                let log = self.manager.chat_log(&tab.id).unwrap_or_default();
                (PathBuf::from(&tab.cwd), log)
            } else if let Some(cwd) = self.manager.recent_cwd(&task.session) {
                self.verify_agent_workspace(&cwd, id)?;
                let log = self.manager.closed_chat_log(&task.session);
                (PathBuf::from(cwd), log)
            } else {
                // Find the root task's folder under `work/`.
                let root_id = chain_ids.first().cloned().unwrap_or_else(|| task.id.clone());
                let folder = self.dir.join("work").join(&root_id);
                if !folder.exists() {
                    std::fs::create_dir_all(&folder)?;
                }
                self.verify_agent_workspace(&folder.to_string_lossy(), id)?;
                (folder, Vec::new())
            };

            let from_agent = task.agent().to_string();
            let from_session = task.session.clone();
            let to_agent_label = target_agent.as_deref().unwrap_or(CLAUDE);
            let prompt = reassign_handover_message(
                &log,
                task.last_result.as_deref(),
                extra_prompt.as_deref(),
                &from_agent,
                to_agent_label,
                &task.title,
            );
            let owner_for_name = new_owner.as_deref().unwrap_or(peer);
            let name = self.tab_name(owner_for_name, &task.title);
            let new_session = self.start_engine_session(&folder, &name, target_agent.as_deref(), &prompt)?;

            let _tasks_lock = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            let mut tasks = self.load()?;
            if let Some(t) = tasks.iter_mut().find(|t| t.id == task.id) {
                if !t.previous_sessions.contains(&t.session) {
                    t.previous_sessions.push(t.session.clone());
                }
                t.session = new_session.clone();
                t.turn = 0;
                t.agent = target_agent;
                t.fallback = None;
                t.closed_at = None;
                t.last_outcome = None;
                t.last_result = None;
                task = t.clone();
            }
            self.save(&tasks)?;
            reassigned_from = Some(json!({ "agent": from_agent, "session": from_session }));
        }

        // 2. Optional ownership transfer to another paired agent.
        if let Some(target_owner) = &new_owner {
            let (chain_ids, all_sessions) = {
                let _tasks_lock = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
                let mut tasks = self.load()?;
                let (c_ids, c_sessions) = chain(&tasks, &task);
                for t in tasks.iter_mut().filter(|t| t.owner == peer && c_ids.contains(&t.id)) {
                    t.owner = target_owner.clone();
                }
                self.save(&tasks)?;
                task.owner = target_owner.clone();
                (c_ids, c_sessions)
            };
            // Rename any open tabs in this chain to reflect the new owner.
            for tab in self.manager.list().into_iter().filter(|s| all_sessions.contains(&s.id)) {
                if self.verify_agent_workspace(&tab.cwd, id).is_ok() {
                    let base = self.tab_name(target_owner, &task.title);
                    let new_title = if tab.engine.as_deref() == Some(FALLBACK) {
                        format!("{base} (Antigravity)")
                    } else {
                        base
                    };
                    let _ = self.manager.rename(&tab.id, &new_title);
                }
            }
            let mut value = self.status(&task);
            value["reassigned"] = json!(chain_ids);
            if let Some(from) = reassigned_from {
                value["reassigned_from"] = from;
            }
            return Ok(value);
        }

        let _ = chain_sessions;
        let mut value = self.status(&task);
        value["reassigned"] = json!(chain_ids);
        if let Some(from) = reassigned_from {
            value["reassigned_from"] = from;
        }
        Ok(value)
    }

    /// Strict ownership lookup for mutating operations (`close`, `reopen`,
    /// `reassign`): distinguishes another agent's task from a missing/person tab.
    fn owned_task_for_mutation(&self, tasks: &[Task], peer: &str, id: &str, action: &str) -> Result<Task> {
        match tasks.iter().find(|t| t.id == id) {
            Some(t) if t.owner == peer => Ok(t.clone()),
            Some(_) => bail!("task {id} was not submitted by this agent; an agent can {action} only its own tasks"),
            None => bail!("no task {id} on this Mac; an agent can {action} only tasks it submitted"),
        }
    }

    // ---- Files and scripts (`crate::agent_access`) ----

    /// The person's grant to `peer`, after the same identity checks as tasks:
    /// agents are on, `peer` is a paired agent in `sync/agents.json`, and
    /// `agents/access.json` names it. No grant, nothing.
    fn grant(&self, peer: &str, action: &str) -> Result<Grant> {
        let refuse = |why: String| -> Result<Grant> {
            self.audit.log(
                peer,
                &self.agent_name(peer),
                action,
                "refused",
                json!({ "reason": why }),
            );
            bail!("{why}")
        };
        if let Err(e) = self.own_agents() {
            return refuse(format!("{e:#}"));
        }
        if !self.trust.is_agent(peer) {
            return refuse("not paired: only a paired agent may use files or scripts".into());
        }
        let path = self.dir.join("access.json");
        let file: AccessFile = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b)
                .with_context(|| format!("{} is not valid", path.display()))?,
            Err(_) => AccessFile::default(),
        };
        match file.agents.get(peer) {
            Some(g) => Ok(g.clone()),
            None => refuse(format!(
                "this agent has no access to files or scripts on this Mac; its owner grants it in {}",
                path.display()
            )),
        }
    }

    fn agent_name(&self, peer: &str) -> String {
        self.trust
            .agents()
            .into_iter()
            .find(|a| a.id == peer)
            .map_or("unknown".into(), |a| a.name)
    }

    fn home() -> PathBuf {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/nonexistent"))
    }

    /// Where `peer` may download from: the granted roots, the outbox, and the
    /// folders of its own tasks (checked as task folders). The second list is
    /// the parts of Commonshell's data folder among them.
    fn download_roots(&self, peer: &str, grant: &Grant) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
        let home = Self::home();
        let mut roots: Vec<PathBuf> = grant
            .download_roots
            .iter()
            .map(|r| access::expand(&home, r))
            .collect();
        // A root at or above the home folder (or `/`) would grant everything: never.
        roots.retain(|r| {
            let c = std::fs::canonicalize(r).unwrap_or_else(|_| r.clone());
            r.is_absolute() && c != Path::new("/") && !home.starts_with(&c)
        });
        let outbox = self.dir.join("outbox");
        let _ = std::fs::create_dir_all(&outbox);
        let mut data = vec![outbox.clone()];
        for t in self.load()?.into_iter().filter(|t| t.owner == peer) {
            let folder = self.dir.join("work").join(&t.id);
            if folder.is_dir()
                && self
                    .verify_agent_workspace(&folder.to_string_lossy(), &t.id)
                    .is_ok()
            {
                data.push(folder);
            }
        }
        roots.extend(data.iter().cloned());
        Ok((roots, data))
    }

    fn data_dir(&self) -> PathBuf {
        self.dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.dir.clone())
    }

    /// `files {}`: the folders `peer` may download from. `files {path}`: what
    /// is in one of them (secrets left out).
    fn files(&self, peer: &str, args: &Value) -> Result<Value> {
        let grant = self.grant(peer, "files")?;
        let (roots, data) = self.download_roots(peer, &grant)?;
        let Some(path) = args["path"].as_str().filter(|p| !p.trim().is_empty()) else {
            let list: Vec<String> = roots
                .iter()
                .filter(|r| r.is_dir())
                .map(|r| r.to_string_lossy().into_owned())
                .collect();
            return Ok(
                json!({ "roots": list, "max_download_bytes": grant.max_download(), "chunk_bytes": access::CHUNK }),
            );
        };
        let path = access::expand(&Self::home(), path.trim());
        let real =
            std::fs::canonicalize(&path).map_err(|_| anyhow!("no folder {}", path.display()))?;
        let inside = roots
            .iter()
            .filter_map(|r| std::fs::canonicalize(r).ok())
            .any(|r| real.starts_with(&r));
        let in_data = real.starts_with(std::fs::canonicalize(self.data_dir()).unwrap_or_default())
            && !data
                .iter()
                .filter_map(|d| std::fs::canonicalize(d).ok())
                .any(|d| real.starts_with(&d));
        if !inside || in_data || access::secret_name(&real).is_some() || !real.is_dir() {
            self.audit.log(
                peer,
                &self.agent_name(peer),
                "files",
                "refused",
                json!({ "path": path }),
            );
            bail!(
                "refused: {} is not a folder this agent may list",
                path.display()
            );
        }
        let mut entries = Vec::new();
        for e in std::fs::read_dir(&real)?.flatten().take(1000) {
            let p = e.path();
            if access::secret_name(Path::new(&e.file_name())).is_some() {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            entries.push(json!({
                "name": e.file_name().to_string_lossy(),
                "path": p.to_string_lossy(),
                "type": if meta.is_dir() { "dir" } else { "file" },
                "size": meta.len(),
            }));
        }
        entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(json!({ "path": real.to_string_lossy(), "entries": entries }))
    }

    /// `download {path, offset?, sha256?}`: up to `CHUNK` bytes of a file from
    /// `offset`, base64, with the whole file's size and SHA-256. The agent puts
    /// the chunks together and checks the hash; passing back `sha256` makes
    /// the Mac refuse a file that changed mid-download.
    fn download(&self, peer: &str, args: &Value) -> Result<Value> {
        let grant = self.grant(peer, "download")?;
        let name = self.agent_name(peer);
        let raw = text(args, "path")?.trim();
        let path = access::expand(&Self::home(), raw);
        let offset = args["offset"].as_u64().unwrap_or(0);
        let checked = (|| -> Result<(PathBuf, u64, u64, String)> {
            let (roots, data) = self.download_roots(peer, &grant)?;
            let real = access::check_download(&path, &roots, &self.data_dir(), &data)?;
            let meta = std::fs::metadata(&real)?;
            if meta.len() > grant.max_download() {
                bail!(
                    "refused: {} is {} MB; this agent may download at most {} MB",
                    path.display(),
                    meta.len() >> 20,
                    grant.max_download() >> 20
                );
            }
            let key = (real.clone(), meta.len(), access::mtime(&meta));
            let cached = self
                .hashes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
                .cloned();
            let sha = match cached {
                Some(sha) => sha,
                None => {
                    let (size, mtime, sha) = access::hash_and_scan(&real)?;
                    if (size, mtime) != (key.1, key.2) {
                        bail!("{} changed while it was read; try again", path.display());
                    }
                    self.hashes
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key.clone(), sha.clone());
                    sha
                }
            };
            if let Some(want) = args["sha256"].as_str()
                && want != sha
            {
                bail!(
                    "{} changed during the download (SHA-256 differs); start again",
                    path.display()
                );
            }
            Ok((real, key.1, key.2, sha))
        })();
        let (real, size, _, sha) = match checked {
            Ok(v) => v,
            Err(e) => {
                self.audit.log(
                    peer,
                    &name,
                    "download",
                    "refused",
                    json!({ "path": path, "reason": format!("{e:#}") }),
                );
                return Err(e);
            }
        };
        if offset > size {
            bail!("offset {offset} is past the end ({size} bytes)");
        }
        let bytes = access::read_chunk(&real, offset, access::CHUNK.min(size - offset))?;
        let end = offset + bytes.len() as u64;
        if offset == 0 {
            self.audit.log(
                peer,
                &name,
                "download",
                "started",
                json!({ "path": real, "size": size, "sha256": sha }),
            );
        }
        if end == size {
            self.audit.log(
                peer,
                &name,
                "download",
                "served",
                json!({ "path": real, "size": size, "sha256": sha }),
            );
        }
        Ok(json!({
            "path": real.to_string_lossy(),
            "size": size,
            "sha256": sha,
            "offset": offset,
            "length": bytes.len(),
            "eof": end == size,
            "data": access::b64(&bytes),
        }))
    }

    /// `exec {script, args?, wait?}`: run a script the person granted, with a
    /// scrubbed environment and time limit; replies with the run (finished if
    /// it ended within `wait` seconds, at most 60; else `exec_status` it).
    /// `exec {command}`: anything else. Refused if dangerous; otherwise a
    /// Claude task in the agent's own folder that runs that exact command only
    /// once the person approves the Bash prompt on the Mac or phone: the task is
    /// careful, so it asks for every command, in Yolo too. `cs-muse result
    /// <task>` reads its output.
    fn exec(&self, peer: &str, args: &Value) -> Result<Value> {
        let grant = self.grant(peer, "exec")?;
        let name = self.agent_name(peer);
        let wait = std::time::Duration::from_secs(args["wait"].as_u64().unwrap_or(30).min(60));
        if let Some(script) = args["script"].as_str() {
            let extra: Vec<String> = match &args["args"] {
                Value::Null => Vec::new(),
                Value::Array(a) => a
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| anyhow!("`args` must be strings"))
                    })
                    .collect::<Result<_>>()?,
                _ => bail!("`args` must be a list of strings"),
            };
            let refuse = |why: String| -> Result<Value> {
                self.audit.log(
                    peer,
                    &name,
                    "exec",
                    "refused",
                    json!({ "script": script, "args": extra, "reason": why }),
                );
                bail!("{why}")
            };
            let Some(s) = grant.scripts.get(script) else {
                let known: Vec<&String> = grant.scripts.keys().collect();
                return refuse(format!(
                    "refused: `{script}` is not a script this agent may run (granted: {known:?})"
                ));
            };
            if s.argv.is_empty() {
                return refuse(format!("refused: script `{script}` has no command"));
            }
            if !extra.is_empty() && !s.allow_args {
                return refuse(format!("refused: script `{script}` takes no arguments"));
            }
            if let Err(e) = access::check_args(&extra) {
                return refuse(format!("{e:#}"));
            }
            let cwd = access::expand(&Self::home(), &s.cwd);
            let Ok(cwd) = std::fs::canonicalize(&cwd) else {
                return refuse(format!(
                    "refused: script `{script}`'s folder {} does not exist",
                    cwd.display()
                ));
            };
            if access::secret_name(&cwd).is_some() || cwd == Self::home() || cwd == Path::new("/") {
                return refuse(format!(
                    "refused: script `{script}` may not run in {}",
                    cwd.display()
                ));
            }
            // Held from the count to the start, so two at once can't both fit.
            let _one_at_a_time = self.starting.lock().unwrap_or_else(|e| e.into_inner());
            if self.runs.running(peer) >= access::MAX_RUNNING {
                return refuse(format!(
                    "refused: {} of this agent's runs are still going; wait for one",
                    access::MAX_RUNNING
                ));
            }
            let mut argv = s.argv.clone();
            argv.extend(extra.iter().cloned());
            let timeout = s
                .timeout_secs
                .unwrap_or(access::DEFAULT_TIMEOUT)
                .clamp(1, access::HARD_TIMEOUT);
            let run = Run {
                run: random_id(),
                owner: peer.to_string(),
                script: script.to_string(),
                argv: argv.clone(),
                cwd: cwd.to_string_lossy().into_owned(),
                started_at: chrono::Utc::now().to_rfc3339(),
                status: "running".into(),
                exit_code: None,
                duration_ms: None,
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
                output_sha256: None,
                error: None,
            };
            let (audit, peer2, name2) = (self.audit.clone(), peer.to_string(), name.clone());
            let started = self.runs.start(run, &s.env, std::time::Duration::from_secs(timeout), move |r| {
                audit.log(&peer2, &name2, "exec", &r.status, json!({
                    "run": r.run, "script": r.script, "argv": r.argv, "cwd": r.cwd,
                    "exit_code": r.exit_code, "duration_ms": r.duration_ms, "output_sha256": r.output_sha256,
                }));
            });
            drop(_one_at_a_time);
            let started = match started {
                Ok(r) => r,
                Err(e) => return refuse(format!("{e:#}")),
            };
            self.audit.log(peer, &name, "exec", "started", json!({ "run": started.run, "script": script, "argv": argv, "cwd": started.cwd, "timeout_secs": timeout }));
            return Ok(self.runs.wait(peer, &started.run, wait)?.view());
        }
        let command = text(args, "command")
            .map_err(|_| anyhow!("pass `script` (a granted script) or `command`"))?
            .trim()
            .to_string();
        let refuse = |why: String| -> Result<Value> {
            self.audit.log(
                peer,
                &name,
                "exec",
                "refused",
                json!({ "command": command, "reason": why }),
            );
            bail!("{why}")
        };
        if command.is_empty() || command.len() > 4096 || command.contains('\0') {
            return refuse("refused: the command is empty or too long".into());
        }
        if let Some(why) = access::blocked(&command) {
            return refuse(format!(
                "refused: {why} is never run for an agent; ask the Mac's owner to run it themselves"
            ));
        }
        if !grant.approval() {
            return refuse("refused: this agent may run only its granted scripts".into());
        }
        let short: String = command.chars().take(60).collect();
        let prompt = format!(
            "An AI agent paired with this Mac asks to run one shell command here. Run exactly this command, \
             once, unchanged, with the Bash tool in the current folder; the Mac's owner approves or denies it in the \
             permission prompt. Do not run any other command, do not change it, do not read or print credentials, \
             keys, tokens or .env files. If the prompt is denied, reply `DENIED` and stop. Otherwise reply with the \
             exit code and the full output.\n\n```sh\n{command}\n```"
        );
        // Careful: every Bash call in its tab asks the person, Yolo included, so the
        // command runs only once they approve it (MUSE-CONTROL-API-DESIGN.md §3.4).
        let task = self.submit_task(
            peer,
            &json!({ "title": format!("Approve command: {short}"), "prompt": prompt, "agent": CLAUDE }),
            true,
        );
        let task = match task {
            Ok(t) => t,
            Err(e) => return refuse(format!("{e:#}")),
        };
        self.audit.log(
            peer,
            &name,
            "exec",
            "needs_approval",
            json!({ "command": command, "task": task["task"] }),
        );
        Ok(json!({
            "status": "needs_approval",
            "task": task["task"],
            "command": command,
            "note": "Runs only after the Mac's owner approves it on the Mac or phone; read the output with `cs-muse result <task> --wait`.",
        }))
    }

    /// `exec_status {run, wait?}`: one of `peer`'s runs.
    fn exec_status(&self, peer: &str, args: &Value) -> Result<Value> {
        self.grant(peer, "exec_status")?;
        let run = access::safe_run_id(text(args, "run")?);
        let wait = std::time::Duration::from_secs(args["wait"].as_u64().unwrap_or(0).min(60));
        Ok(self.runs.wait(peer, &run, wait)?.view())
    }

    /// `peer`'s grant, if it has one; `None` if not (a deny needs none). Same
    /// identity checks as [`Self::grant`].
    fn grant_if_any(&self, peer: &str) -> Result<Option<Grant>> {
        self.own_agents()?;
        if !self.trust.is_agent(peer) {
            bail!("not paired");
        }
        let path = self.dir.join("access.json");
        let file: AccessFile = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} is not valid", path.display()))?,
            Err(_) => AccessFile::default(),
        };
        Ok(file.agents.get(peer).cloned())
    }

    /// The open tab of one of `peer`'s tasks, checked to be in that task's own
    /// folder under `agents/work/`: no other tab is ever reachable.
    fn own_task_tab(&self, task: &Task) -> Result<cs_session::SessionInfo> {
        let tab = self
            .manager
            .list()
            .into_iter()
            .find(|s| s.id == task.session)
            .ok_or_else(|| anyhow!("task {}'s tab is closed; nothing to answer", task.id))?;
        self.verify_agent_workspace(&tab.cwd, &task.id)?;
        Ok(tab)
    }

    /// One open prompt as an agent sees it: redacted input, its SHA-256, the
    /// grade and signature the Mac computes, and whether this agent may allow it.
    fn prompt_view(&self, task: &Task, tab_cwd: &str, grant: Option<&Grant>, item: &ChatItem) -> Option<Value> {
        let ChatItem::Permission { request_id, tool_name, description, input, decision: None, .. } = item else {
            return None;
        };
        let cwd = Path::new(tab_cwd);
        let careful = cs_session::tasks::is_careful(&self.state_dir(), cwd);
        let mut v = json!({
            "task": task.id,
            "request_id": request_id,
            "tool": tool_name,
            "input": access::redact_value(input),
            "input_sha256": access::input_sha256(input),
        });
        if let Some(d) = description {
            v["description"] = json!(access::redact(d));
        }
        match grade::classify(&grade::action(tool_name, input, cwd), cwd, &Self::home()) {
            Ok((g, sig, reason)) => {
                v["grade"] = json!(g);
                v["signature"] = json!(sig);
                v["reason"] = json!(reason);
            }
            Err(why) => v["reason"] = json!(why),
        }
        match access::may_allow(grant, tool_name, input, cwd, &Self::home(), careful) {
            Ok(_) => v["can_allow"] = json!(true),
            Err(why) => {
                v["can_allow"] = json!(false);
                v["why_not"] = json!(why);
            }
        }
        Some(v)
    }

    /// The app's data folder (`agents/` is in it).
    fn state_dir(&self) -> PathBuf {
        self.dir.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    /// `prompts {task?}`: the open permission prompts of `peer`'s own tasks
    /// (or one of them), with what the Mac would let it do about each.
    fn prompts(&self, peer: &str, args: &Value) -> Result<Value> {
        let grant = self.grant_if_any(peer)?;
        let tasks: Vec<Task> = match args["task"].as_str().map(str::trim) {
            Some(id) if !id.is_empty() => vec![self.task(peer, id)?],
            _ => {
                let mut seen = HashSet::new();
                // Newest record per session: a follow-up shares its parent's tab.
                let mut own: Vec<Task> = self.load()?.into_iter().filter(|t| t.owner == peer).collect();
                own.reverse();
                own.into_iter().filter(|t| seen.insert(t.session.clone())).collect()
            }
        };
        let mut out = Vec::new();
        for task in &tasks {
            let Ok(tab) = self.own_task_tab(task) else { continue };
            let log = self.manager.chat_log(&task.session).unwrap_or_default();
            out.extend(log.iter().filter_map(|i| self.prompt_view(task, &tab.cwd, grant.as_ref(), i)));
        }
        Ok(json!({ "prompts": out }))
    }

    /// `answer_prompt {task, request_id?, decision, input_sha256?}`: answer,
    /// once, a permission prompt in the tab of one of `peer`'s own tasks, for
    /// the person (MUSE-CONTROL-API-DESIGN.md §1.3). `deny` is always allowed
    /// on its own tasks. `allow` needs the person's `approve_prompts` grant and
    /// passes [`access::may_allow`] (recomputed here: grade ceiling, hard
    /// rules, blocklist, secrets, never an `exec {command}` task). Never "for
    /// the session", never learned trust ([`Manager::respond_as_agent`]); the
    /// card says who answered. With `input_sha256`, the prompt's input must be
    /// the one the agent saw. A refused allow leaves the prompt for the person
    /// and replies `left_for_owner`. Everything is audited with the full command.
    fn answer_prompt(&self, peer: &str, args: &Value) -> Result<Value> {
        let id = text(args, "task")?.trim().to_string();
        let name = self.agent_name(peer);
        let wanted = args["request_id"].as_str().map(str::to_string);
        let refuse = |why: String| -> Result<Value> {
            self.audit.log(
                peer,
                &name,
                "answer_prompt",
                "refused",
                json!({ "task": id, "request_id": wanted, "reason": why }),
            );
            bail!("{why}")
        };
        let grant = match self.grant_if_any(peer) {
            Ok(g) => g,
            Err(e) => return refuse(format!("{e:#}")),
        };
        let task = match self.task(peer, &id) {
            Ok(t) => t,
            Err(e) => return refuse(format!("{e:#}")),
        };
        let decision = match text(args, "decision")?.trim() {
            "allow" => Decision::Allow,
            "deny" => Decision::Deny,
            other => return refuse(format!("`decision` must be `allow` or `deny`, not `{other}`")),
        };
        let tab = match self.own_task_tab(&task) {
            Ok(t) => t,
            Err(e) => return refuse(format!("{e:#}")),
        };
        let log = self.manager.chat_log(&task.session)?;
        let open = log.iter().find_map(|i| match i {
            ChatItem::Permission { request_id, tool_name, input, decision: None, .. }
                if wanted.as_deref().is_none_or(|w| w == request_id) =>
            {
                Some((request_id.clone(), tool_name.clone(), input.clone()))
            }
            _ => None,
        });
        let Some((request_id, tool, input)) = open else {
            return refuse(format!("task {id} has no open permission prompt to answer"));
        };
        let sha = access::input_sha256(&input);
        let mut detail = json!({
            "task": id, "request_id": request_id, "tool": tool,
            "decision": if decision == Decision::Allow { "allow" } else { "deny" },
            "input_sha256": sha,
        });
        // The full command (or path), so the log shows exactly what was answered.
        for key in ["command", "file_path", "path", "url"] {
            if let Some(v) = input[key].as_str() {
                detail[key] = json!(v);
            }
        }
        if let Some(seen) = args["input_sha256"].as_str()
            && seen != sha
        {
            let why = "refused: the prompt's input changed since the agent saw it; read it again".to_string();
            detail["reason"] = json!(why);
            self.audit.log(peer, &name, "answer_prompt", "refused", detail);
            bail!("{why}");
        }
        if decision == Decision::Allow {
            let careful = cs_session::tasks::is_careful(&self.state_dir(), Path::new(&tab.cwd));
            match access::may_allow(grant.as_ref(), &tool, &input, Path::new(&tab.cwd), &Self::home(), careful) {
                Ok((g, sig)) => {
                    detail["grade"] = json!(g);
                    detail["signature"] = json!(sig);
                }
                Err(why) => {
                    detail["reason"] = json!(why);
                    self.audit.log(peer, &name, "answer_prompt", "left_for_owner", detail);
                    bail!("{why}");
                }
            }
        }
        if let Err(e) = self.manager.respond_as_agent(&task.session, &request_id, decision, &name) {
            detail["reason"] = json!(format!("{e:#}"));
            self.audit.log(peer, &name, "answer_prompt", "error", detail);
            return Err(e);
        }
        let outcome = if decision == Decision::Allow { "allowed" } else { "denied" };
        self.audit.log(peer, &name, "answer_prompt", outcome, detail);
        Ok(json!({ "task": id, "request_id": request_id, "tool": tool, "decision": outcome }))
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

    /// Whether `peer` may start a task now (switch, daily cap, concurrent cap).
    fn may_start_limits(&self, peer: &str) -> Result<()> {
        self.own_agents()?;
        let (daily, concurrent) = self.manager.settings().agent_tasks.limits();
        let mine: Vec<Task> = self.load()?.into_iter().filter(|t| t.owner == peer).collect();
        let today = started_in_a_day(&mine, chrono::Utc::now());
        if let Some(daily) = daily.filter(|&d| today >= d as usize) {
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
        Ok(())
    }

    /// The task, if `peer` owns it. Someone else's reads as missing.
    fn task(&self, peer: &str, id: &str) -> Result<Task> {
        self.load()?.into_iter().find(|t| t.id == id && t.owner == peer).ok_or_else(|| anyhow!("no task {id}"))
    }

    fn status(&self, task: &Task) -> Value {
        let base = |status: &str| {
            let mut v = json!({
                "task": task.id,
                "owner": task.owner,
                "title": task.title,
                "created_at": task.created_at,
                "status": status,
            });
            if let Some(parent) = &task.continues {
                v["continues"] = json!(parent);
            }
            v["agent"] = json!(task.agent());
            if let Some(r) = &task.routing {
                v["routing"] = json!(r);
            }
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
            let mut value = base("closed");
            if let Some(closed_at) = &task.closed_at {
                value["closed_at"] = json!(closed_at);
            }
            // Closed tasks still expose their full result: from the snapshot
            // saved before closing, or read back from the saved transcript.
            let mut final_outcome = task.last_outcome.clone();
            let mut final_result = task.last_result.clone();
            if final_result.is_none() {
                let log = self.manager.closed_chat_log(&task.session);
                if !log.is_empty() {
                    let (st, res) = outcome(&log, task.turn, Status::Stopped);
                    if matches!(st, "done" | "failed") {
                        final_outcome.get_or_insert_with(|| st.to_string());
                        final_result = res;
                    }
                }
            }
            if let Some(fo) = final_outcome {
                value["final_status"] = json!(fo);
            }
            if let Some(r) = final_result {
                value["result"] = json!(r);
            }
            return value;
        };
        // Not failed: Antigravity is about to take it over.
        if self.to_hand_over(task).is_some() {
            return base("running");
        }
        let log = self.manager.chat_log(&task.session).unwrap_or_default();
        let (mut state, mut result) = outcome(&log, task.turn, info.status);
        // A reopened tab whose transcript wasn't reloaded yet is idle (`Ready`
        // or `Stopped`), not running: restore its known finished outcome/result.
        if state == "running"
            && matches!(info.status, Status::Ready | Status::Stopped)
            && let Some(prev) = task.last_outcome.as_deref()
            && matches!(prev, "done" | "failed")
        {
            state = if prev == "failed" { "failed" } else { "done" };
            result = task.last_result.clone();
        }
        if let (Some(Fallback { error: Some(e), .. }), Some(said)) = (&task.fallback, &mut result) {
            said.push_str(&format!("\n\nAntigravity could not take over: {e}"));
        }
        let mut value = base(state);
        if let Some(result) = result {
            value["result"] = json!(result);
        } else if matches!(state, "running" | "waiting") {
            let (partial, activity) = live_progress(&log, task.turn);
            if let Some(p) = partial {
                value["partial"] = json!(p);
            }
            if let Some(a) = activity {
                value["activity"] = a;
            }
            if state == "waiting"
                && let Some(perm) = pending_permission(&log, task.turn)
            {
                value["waiting_for"] = perm;
            }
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

fn parse_agent_arg(val: &Value) -> Result<Option<String>> {
    match val.as_str().map(str::trim) {
        None | Some("" | "auto") => Ok(None),
        Some(a @ (CLAUDE | FALLBACK)) => Ok(Some(a.to_string())),
        Some(other) => bail!("no agent called {other}: use auto, {CLAUDE} or {FALLBACK}"),
    }
}

/// Slice of `log` belonging to `turn` (items after the `turn`th user message,
/// up to the next user message if any).
fn turn_slice(log: &[ChatItem], turn: usize) -> Option<&[ChatItem]> {
    let mut users = 0;
    let start = log.iter().position(|i| {
        let user = matches!(i, ChatItem::User { .. });
        users += user as usize;
        user && users > turn
    })?;
    let rest = &log[start + 1..];
    let end = rest.iter().position(|i| matches!(i, ChatItem::User { .. })).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Live monitoring snapshot while a turn is in progress: any assistant text
/// streamed so far plus tool activity counts.
fn live_progress(log: &[ChatItem], turn: usize) -> (Option<String>, Option<Value>) {
    let Some(items) = turn_slice(log, turn) else { return (None, None) };
    let mut partial = Vec::new();
    let mut tool_calls = 0usize;
    let mut last_tool: Option<String> = None;
    for item in items {
        match item {
            ChatItem::Text { text } if !text.trim().is_empty() => partial.push(text.trim().to_string()),
            ChatItem::ToolUse { name, .. } => {
                tool_calls += 1;
                last_tool = Some(name.clone());
            }
            _ => {}
        }
    }
    let partial = (!partial.is_empty()).then(|| partial.join("\n\n"));
    let activity = (tool_calls > 0).then(|| json!({ "tool_calls": tool_calls, "last_tool": last_tool }));
    (partial, activity)
}

/// The first unanswered permission prompt in `turn`, if any.
fn pending_permission(log: &[ChatItem], turn: usize) -> Option<Value> {
    let items = turn_slice(log, turn)?;
    items.iter().find_map(|i| match i {
        ChatItem::Permission { request_id, tool_name, description, input, decision: None, .. } => {
            let mut v = json!({
                "tool": tool_name,
                "request_id": request_id,
                "input": access::redact_value(input),
                "input_sha256": access::input_sha256(input),
            });
            if let Some(d) = description {
                v["description"] = json!(d);
            }
            Some(v)
        }
        _ => None,
    })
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

/// The ids of all tasks in `task`'s chain (same owner), and all of their
/// sessions (active, Antigravity `fallback.from`, and `previous_sessions`).
/// Connected across BOTH shared sessions AND `continues` parent/child links,
/// so closing a parent always closes every follow-up and every tab in the chain.
fn chain(tasks: &[Task], task: &Task) -> (Vec<String>, Vec<String>) {
    let sessions_of = |t: &Task| -> Vec<String> {
        let mut s = Vec::new();
        if !t.session.is_empty() {
            s.push(t.session.clone());
        }
        if let Some(f) = &t.fallback
            && !f.from.is_empty()
        {
            s.push(f.from.clone());
        }
        s.extend(t.previous_sessions.iter().filter(|id| !id.is_empty()).cloned());
        s
    };
    let mut ids: HashSet<String> = HashSet::from([task.id.clone()]);
    let mut sessions: Vec<String> = Vec::new();
    for s in sessions_of(task) {
        if !sessions.contains(&s) {
            sessions.push(s);
        }
    }
    loop {
        let mut changed = false;
        for t in tasks.iter().filter(|t| t.owner == task.owner) {
            let t_sessions = sessions_of(t);
            let linked_by_session = t_sessions.iter().any(|s| sessions.contains(s));
            let linked_by_continues = ids.contains(&t.id)
                || t.continues.as_ref().is_some_and(|p| ids.contains(p))
                || tasks.iter().any(|other| {
                    other.owner == task.owner
                        && ids.contains(&other.id)
                        && other.continues.as_deref() == Some(t.id.as_str())
                });
            if linked_by_session || linked_by_continues {
                if ids.insert(t.id.clone()) {
                    changed = true;
                }
                for s in t_sessions {
                    if !sessions.contains(&s) {
                        sessions.push(s);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    // Keep original task-list order for deterministic output.
    let ordered_ids = tasks.iter().filter(|t| t.owner == task.owner && ids.contains(&t.id)).map(|t| t.id.clone()).collect();
    (ordered_ids, sessions)
}

/// What the agent taking over from Claude is told: the task Claude was on
/// (the last message in `log`), and what was said and done before and since,
/// if anything was.
fn handover_message(log: &[ChatItem], limit: &str) -> String {
    let Some(at) = log.iter().rposition(|i| matches!(i, ChatItem::User { .. })) else {
        return String::new();
    };
    let ChatItem::User { text: task } = &log[at] else { return String::new() };
    let cut = |s: &str, n: usize| match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    };
    let lines = |items: &[ChatItem]| -> Vec<String> {
        let line = |i: &ChatItem| match i {
            ChatItem::User { text } => Some(format!("User: {text}")),
            ChatItem::Text { text } if text.trim() != limit.trim() => Some(format!("Claude: {text}")),
            ChatItem::ToolUse { name, input, .. } => {
                Some(format!("Claude used {name}: {}", cut(&input.to_string(), 1000)))
            }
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

/// Prompt sent to the new engine when Muse explicitly reassigns a task.
fn reassign_handover_message(
    log: &[ChatItem],
    last_result: Option<&str>,
    extra_prompt: Option<&str>,
    from_agent: &str,
    to_agent: &str,
    title: &str,
) -> String {
    let cut = |s: &str, n: usize| match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    };
    let mut history: Vec<String> = log
        .iter()
        .filter_map(|i| match i {
            ChatItem::User { text } => Some(format!("User: {text}")),
            ChatItem::Text { text } => Some(format!("{from_agent}: {text}")),
            ChatItem::ToolUse { name, input, .. } => Some(format!("{from_agent} used {name}: {}", cut(&input.to_string(), 1000))),
            ChatItem::ToolResult { content, .. } => Some(format!("Result: {}", cut(content, 1000))),
            _ => None,
        })
        .collect();
    if history.is_empty() && let Some(res) = last_result.filter(|r| !r.trim().is_empty()) {
        history.push(format!("{from_agent}: {res}"));
    }
    let lead = match extra_prompt {
        Some(p) => p.to_string(),
        None => format!("Continue and complete task \"{title}\" (reassigned from {from_agent} to {to_agent})."),
    };
    if history.is_empty() {
        return lead;
    }
    let mut so_far = history.join("\n\n");
    if so_far.len() > MAX_HANDOVER {
        let from = (so_far.len() - MAX_HANDOVER..).find(|&i| so_far.is_char_boundary(i)).unwrap_or(0);
        so_far = format!("…{}", &so_far[from..]);
    }
    format!(
        "{lead}\n\n<reassignment>\nThis task was reassigned from {from_agent} to {to_agent} in the same folder. \
         Review what has already been done and continue from there:\n\n{so_far}\n</reassignment>"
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

    fn stub_task(id: &str, owner: &str, session: &str) -> Task {
        Task {
            id: id.into(),
            owner: owner.into(),
            session: session.into(),
            title: "t".into(),
            created_at: String::new(),
            turn: 0,
            continues: None,
            agent: None,
            fallback: None,
            previous_sessions: Vec::new(),
            closed_at: None,
            last_outcome: None,
            last_result: None,
            routing: None,
        }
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
        assert!(t.previous_sessions.is_empty());
        assert!(t.closed_at.is_none());
        assert!(t.last_result.is_none());
    }

    #[test]
    fn chain_follows_continues_fallback_and_previous_sessions_within_owner() {
        let mut parent = stub_task("p", "muse", "s2");
        parent.previous_sessions = vec!["s1".into()];
        let mut child = stub_task("c", "muse", "s3");
        child.continues = Some("p".into());
        let mut grandchild = stub_task("g", "muse", "s4");
        grandchild.continues = Some("c".into());
        grandchild.fallback = Some(Fallback {
            from: "s3b".into(),
            limit: Limit { message: "limit".into(), resets_at: None },
            error: None,
        });
        // Unrelated task by another agent even if same session string.
        let other = stub_task("x", "other", "s2");
        let all = [parent.clone(), child.clone(), grandchild.clone(), other];

        let (ids, sessions) = chain(&all, &parent);
        assert_eq!(ids, vec!["p", "c", "g"]);
        for s in ["s1", "s2", "s3", "s3b", "s4"] {
            assert!(sessions.contains(&s.to_string()), "missing {s} in {sessions:?}");
        }
        // Starting from the leaf finds the exact same chain.
        let (ids2, _) = chain(&all, &grandchild);
        assert_eq!(ids2, vec!["p", "c", "g"]);
    }

    #[test]
    fn live_progress_and_pending_permission_surface_mid_turn_details() {
        let log = [
            ChatItem::User { text: "check repo".into() },
            ChatItem::Text { text: "Inspecting files".into() },
            ChatItem::ToolUse { id: "t1".into(), name: "Read".into(), input: json!({"path": "a"}) },
            ChatItem::Permission {
                request_id: "r1".into(),
                tool_use_id: Some("t1".into()),
                tool_name: "Bash".into(),
                description: Some("Run tests".into()),
                input: json!({}),
                suggestions: vec![],
                decision: None,
                answered_by: None,
            },
        ];
        let (partial, activity) = live_progress(&log, 0);
        assert_eq!(partial.as_deref(), Some("Inspecting files"));
        assert_eq!(activity, Some(json!({"tool_calls": 1, "last_tool": "Read"})));
        let perm = pending_permission(&log, 0).unwrap();
        assert_eq!(
            perm,
            json!({"tool": "Bash", "description": "Run tests", "request_id": "r1", "input": {},
                   "input_sha256": access::input_sha256(&json!({}))})
        );
    }

    #[test]
    fn a_handover_includes_tool_use_before_the_limit() {
        let user = |t: &str| ChatItem::User { text: t.into() };
        let said = |t: &str| ChatItem::Text { text: t.into() };
        // Work done before hitting the limit is included, minus the limit text itself.
        let log2 = [
            user("fix bug"),
            said("checked foo.rs"),
            ChatItem::ToolUse { id: "t1".into(), name: "Read".into(), input: json!({"path": "foo.rs"}) },
            ChatItem::ToolResult { tool_use_id: "t1".into(), content: "fn main() {}".into(), is_error: false },
            said("LIMIT"),
        ];
        let msg = handover_message(&log2, "LIMIT");
        assert!(msg.starts_with("fix bug\n\n<handover>"), "{msg}");
        assert!(msg.contains("Claude: checked foo.rs"), "{msg}");
        assert!(msg.contains("Claude used Read"), "{msg}");
        assert!(!msg.contains("Claude: LIMIT"), "{msg}");
    }

    #[test]
    fn the_daily_cap_counts_the_last_24_hours() {
        let now = chrono::Utc::now();
        let task = |created_at: String| Task {
            created_at,
            ..stub_task("t", "a", "s")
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

    #[test]
    fn chain_is_isolated_by_owner_and_ignores_unrelated_openaloud_tasks() {
        let mut parent = stub_task("parent1", "muse", "s-parent");
        parent.previous_sessions = vec!["s-parent-old".into()];
        let mut followup = stub_task("follow1", "muse", "s-parent");
        followup.continues = Some("parent1".into());

        // Same-owner OpenAloud tasks (done + running) in separate sessions must NEVER be pulled in.
        let mut oa_done = stub_task("oa-done", "muse", "s-oa-done");
        oa_done.title = "OpenAloud iOS: audit Pro vs Free feature gating".into();
        let mut oa_running = stub_task("oa-run", "muse", "s-oa-run");
        oa_running.title = "OpenAloud: build scan cleanup smallest version (on-device rules, no LLM)".into();

        // Another owner's task even if it somehow shared a session or continues id must NEVER be pulled in.
        let mut foreign = stub_task("oa-foreign", "other-agent", "s-parent");
        foreign.continues = Some("parent1".into());
        foreign.title = "OpenAloud external".into();

        // Empty session IDs must never accidentally link unrelated tasks.
        let empty_a = stub_task("empty-a", "muse", "");
        let empty_b = stub_task("empty-b", "muse", "");

        let all = vec![parent.clone(), followup, oa_done, oa_running, foreign, empty_a.clone(), empty_b];
        let (ids, sessions) = chain(&all, &parent);
        assert_eq!(ids, vec!["parent1", "follow1"]);
        assert_eq!(sessions, vec!["s-parent", "s-parent-old"]);

        let (empty_ids, empty_sessions) = chain(&all, &empty_a);
        assert_eq!(empty_ids, vec!["empty-a"]);
        assert!(empty_sessions.is_empty());
    }

    #[test]
    fn legacy_openaloud_tasks_json_deserializes_without_loss() {
        // Exact pre-ownership JSON shape from ~/.commonshell/agents/tasks.json.
        let raw = json!([
            {
                "id": "3e933cff3de8a2b976df0447",
                "owner": "2c14d67c1dcc3b3974f33aad99974d0fb954affced66e95445d5badbd0303ab2",
                "session": "sess-scan-cleanup",
                "title": "OpenAloud: build scan cleanup smallest version (on-device rules, no LLM)",
                "created_at": "2026-12-05T12:25:00Z",
                "turn": 0,
                "fallback": {
                    "from": "sess-claude-old",
                    "limit": {
                        "message": "You've hit your 5-hour limit",
                        "resets_at": 1796475000
                    }
                }
            },
            {
                "id": "2245edbc0000000000000001",
                "owner": "2c14d67c1dcc3b3974f33aad99974d0fb954affced66e95445d5badbd0303ab2",
                "session": "sess-pricing",
                "title": "OpenAloud - make yearly $19.99 + lifetime $39.99 the pricing canon everywhere",
                "created_at": "2026-12-05T11:00:00Z",
                "turn": 1,
                "continues": "ba50c5530000000000000001"
            }
        ]);
        let tasks: Vec<Task> = serde_json::from_value(raw).expect("legacy tasks.json must deserialize cleanly");
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].agent(), FALLBACK);
        assert!(tasks[0].previous_sessions.is_empty());
        assert!(tasks[0].closed_at.is_none());
        assert!(tasks[0].last_result.is_none());
        assert_eq!(tasks[1].continues.as_deref(), Some("ba50c5530000000000000001"));
        assert_eq!(tasks[1].turn, 1);
    }
}
