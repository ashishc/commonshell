//! Agent sessions: each tab runs the `claude` CLI, either interactively in a
//! pseudo-terminal or headless with stream-json I/O for the chat view.
//!
//! One global mode applies to every tab. Switching it stops each running
//! process and resumes the same Claude session in the other mode, so the
//! conversation carries over. Nothing here knows about Tauri: events go to a
//! sink, so a phone relay can drive chat mode through the same manager.

pub mod acp;
pub mod antigravity;
pub mod api;
pub mod chat;
pub mod codex;
pub mod cli;
pub mod engines;
pub mod files;
mod shell_paths;
pub mod grade;
pub mod kiro;
pub mod legacy;
pub mod made;
pub mod history_search;
pub mod observe;
pub mod power;
pub mod sandbox;
pub mod spawn;
pub mod tasks;
pub mod terminal;
pub mod titles;
pub mod trust;
pub mod workspace;
pub mod agents;
pub mod worktree;

use terminal::{Screen, TerminalPrompt};

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub use chat::{ChatItem, Decision};
pub use titles::TitleSource;

/// Closed sessions remembered for the Sessions list.
const RECENT_LIMIT: usize = 200;

/// Terminal output kept per session for a view that attaches late.
const SCROLLBACK: usize = 512 * 1024;
/// stderr kept to explain why a chat process died.
const STDERR_TAIL: usize = 4 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Terminal,
    Chat,
}

/// Window appearance. `System` follows macOS light/dark as it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// A user-configured shell command launched from the New ▾ menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomCommand {
    pub id: String,
    pub label: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub theme: Theme,
    /// Where new sessions start; home when unset.
    pub default_cwd: Option<String>,
    /// Explicit `claude` path; searched on the login PATH when unset.
    pub claude_path: Option<String>,
    /// Passed as `--model`.
    pub model: Option<String>,
    /// Passed as `--permission-mode`. Chat mode cannot answer permission
    /// prompts, so denied tools are reported at the end of the turn.
    pub permission_mode: Option<String>,
    /// Name tabs from what they're about (see `titles`).
    pub auto_titles: bool,
    /// While on mains power, keep the Mac from sleeping so a paired phone can
    /// reach it (see `power`). Applies once `enable_power` is called.
    pub keep_awake: bool,
    /// Start Commonshell in the background at login, so a paired phone can
    /// reach sessions after a restart. Applied by the desktop app, and only
    /// while a phone is paired.
    pub open_at_login: bool,
    /// Coding agents besides the built-in ones, or overrides of them (see `engines`).
    pub engines: Vec<engines::Engine>,
    /// User-configured shell commands shown in the New ▾ menu.
    #[serde(default)]
    pub custom_commands: Vec<CustomCommand>,
    /// How permission requests are graded and answered (see `grade`).
    pub permissions: grade::Mode,
    /// Where the phone web app is hosted; the pairing QR code links there.
    /// Unset: the app's default address.
    pub phone_web_url: Option<String>,
    /// The Claude Code agent new Claude tabs run (`--agent`, see `agents`).
    /// Unset: Claude Code's own default.
    pub agent: Option<String>,
    /// The app being built, which agents open in the microbrowser to see and
    /// use its UI: its address, e.g. http://localhost:3000.
    pub app_url: Option<String>,
    /// How to start that app (run in the session's folder) when it isn't up.
    pub app_start: Option<String>,
    /// Start agents in the home folder itself without asking first (see
    /// [`trust::HOME_QUESTION`]).
    pub allow_home: bool,
    /// Tasks from paired AI agents: who may send them, what they are billed
    /// to, and how many (see [`tasks`]).
    pub agent_tasks: tasks::AgentTasks,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            theme: Theme::default(),
            default_cwd: None,
            claude_path: None,
            model: None,
            permission_mode: None,
            auto_titles: true,
            keep_awake: true,
            open_at_login: true,
            engines: Vec::new(),
            custom_commands: Vec::new(),
            // Public default: reads and project edits go ahead, commands ask until trusted.
            permissions: grade::Mode::Balanced,
            phone_web_url: None,
            agent: None,
            app_url: None,
            app_start: None,
            allow_home: false,
            agent_tasks: tasks::AgentTasks::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Restored from a previous run; starts when its tab is first shown.
    Stopped,
    Starting,
    /// Running and waiting for input.
    Ready,
    /// Chat mode: a turn is in progress.
    Busy,
    /// Claude is waiting for a permission answer (in terminal mode: a menu
    /// is on screen, see `SessionInfo::prompt`).
    Waiting,
    Exited,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    /// Also the Claude Code session id, so `--resume <id>` finds it.
    pub id: String,
    pub title: String,
    pub title_source: TitleSource,
    pub cwd: String,
    /// Mode of the current (or last) process.
    pub mode: Mode,
    pub status: Status,
    /// A Commonshell agent session: learning memory is wired in (see [`Manager::set_agent`]).
    pub agent: bool,
    /// A plain shell (the login shell), not Claude: always a terminal,
    /// whatever the mode.
    pub shell: bool,
    /// The coding agent it runs when not Claude Code (an `engines` id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// That agent's own id for the conversation, to load it again.
    #[serde(skip)]
    pub engine_session: Option<String>,
    /// The menu waiting on an answer: Claude Code's in terminal mode, or
    /// "trust this folder?" before a chat-mode agent starts (see `trust`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<TerminalPrompt>,
    /// The git worktree it runs in, when it has its own (see [`worktree`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<worktree::Worktree>,
    /// A shell tab where the person started Claude Code, Kiro or Antigravity by hand:
    /// which one, so a phone can show it as chat (see [`cli`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli_agent: Option<cli::CliAgent>,
    /// The Claude Code agent (`--agent`) this tab was started with, picked
    /// in the New menu. Unset: the default agent in settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_agent: Option<String>,
    /// The custom command id this tab runs (`settings.custom_commands`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_command: Option<String>,
    /// A CSPA worker: it runs without asking, behind the gate hook (see
    /// [`Manager::create_worker`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gated: bool,
    /// Monotonic per-session revision bumped on every status, prompt or title change,
    /// so UI snapshots (`list`/`create`/`reopen`) never overwrite newer live events.
    pub rev: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    /// Terminal bytes (base64). `offset` counts bytes since the last reset, so
    /// a view that loaded the scrollback can drop chunks it already has.
    Pty {
        id: String,
        offset: u64,
        data: String,
    },
    /// The terminal process was replaced; clear the screen.
    PtyReset { id: String },
    /// Chat item number `seq` in the session's log.
    Chat {
        id: String,
        seq: usize,
        item: ChatItem,
    },
    /// Chat item number `seq` changed (a permission request was answered).
    ChatUpdate {
        id: String,
        seq: usize,
        item: ChatItem,
    },
    /// The chat log was rebuilt (mode switch, restart); fetch it again.
    ChatReset { id: String },
    /// A session was opened, closed or reopened (here or from a phone);
    /// refresh the tab list.
    SessionsChanged,
    /// The session was renamed (automatically or by the person).
    Title {
        id: String,
        title: String,
        title_source: TitleSource,
        rev: u64,
    },
    Status {
        id: String,
        status: Status,
        mode: Mode,
        rev: u64,
    },
    /// A menu appeared (or went away): Claude Code's on screen in terminal
    /// mode, or Commonshell's "trust this folder?" before a chat starts.
    Prompt {
        id: String,
        prompt: Option<TerminalPrompt>,
        rev: u64,
    },
    /// Tell the person: the session is blocked waiting for them, or they
    /// asked to be told. Sent by the app (never by the session itself) to
    /// this Mac's window and the phones paired with it.
    Notify {
        id: String,
        title: String,
        body: String,
        /// `waiting` (a question or permission prompt), `asked` or `assistant`.
        reason: String,
        /// Commonshell was the focused window on the Mac, so the person is
        /// there and has seen it: phones stay quiet.
        at_mac: bool,
        /// From CSPA (`reason` is `assistant`, no session): the card or the
        /// project to open.
        #[serde(skip_serializing_if = "Option::is_none")]
        card: Option<String>,
    },
    /// Files in the session folder were changed by a person, here or on a
    /// phone (saved, created, renamed, deleted, uploaded): views reload.
    Files { id: String },
}

pub type Sink = Arc<dyn Fn(SessionEvent) + Send + Sync>;

/// A row in the Sessions list: an open tab or a closed session that can be reopened.
#[derive(Debug, Clone, Serialize)]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    pub cwd: String,
    /// Open in a tab right now.
    pub open: bool,
    /// Tab status, for open sessions.
    pub status: Option<Status>,
    /// Unix seconds of the last change to the conversation (or of closing).
    pub last_active: Option<u64>,
    /// The first prompt, as a preview.
    pub preview: Option<String>,
    /// A shell tab (open ones only; closed shells aren't listed).
    pub shell: bool,
    /// The coding agent other than Claude Code that runs it (`"kiro"`…).
    pub engine: Option<String>,
}

#[derive(Serialize)]
pub struct PtySnapshot {
    pub data: String,
    pub offset: u64,
}

/// What a terminal shows right now, as plain text, and its size: a phone
/// draws it read-only without the scrollback, and without resizing the Mac's
/// terminal to fit.
#[derive(Serialize)]
pub struct PtyScreen {
    pub text: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Serialize, Deserialize, Default)]
struct SavedState {
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    sessions: Vec<SavedSession>,
    /// Closed sessions, most recently closed first.
    #[serde(default)]
    recent: Vec<RecentSession>,
    /// The tab that was in front.
    #[serde(default)]
    active: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedSession {
    id: String,
    title: String,
    #[serde(default)]
    title_source: TitleSource,
    cwd: String,
    #[serde(default)]
    agent: bool,
    #[serde(default)]
    shell: bool,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    engine_session: Option<String>,
    #[serde(default)]
    worktree: Option<worktree::Worktree>,
    #[serde(default)]
    claude_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_command: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecentSession {
    id: String,
    title: String,
    #[serde(default)]
    title_source: TitleSource,
    cwd: String,
    closed_at: u64,
    #[serde(default)]
    agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worktree: Option<worktree::Worktree>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claude_agent: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gated: bool,
}

/// The folder a CSPA worker may change, for its gate hook (`cs gate`).
pub const GATE_ROOT: &str = "CS_GATE_ROOT";

/// Called with (session id, cwd) after an agent tab is closed.
pub type OnAgentClose = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The learnings to recall for a task: (cwd, the first message) -> a digest.
pub type RecallFn = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// How agent sessions launch and what happens when one closes (set by the app).
#[derive(Clone)]
pub struct AgentSetup {
    /// Extra `claude` arguments (MCP servers, hooks).
    pub args: Vec<String>,
    /// Appended to Claude's system prompt, after the app note.
    pub note: String,
    /// Called with (session id, cwd) after an agent tab is closed.
    pub on_close: Option<OnAgentClose>,
    /// MCP servers every other coding agent gets with each session (ACP),
    /// so learning memory works whichever agent a tab runs.
    pub mcp: Vec<acp::McpServer>,
    /// Recall for other coding agents' first message (Claude gets it from
    /// its hooks).
    pub recall: Option<RecallFn>,
}

enum Proc {
    Pty {
        master: Box<dyn MasterPty + Send>,
        writer: Box<dyn Write + Send>,
        killer: Box<dyn ChildKiller + Send + Sync>,
        /// The program the tab started (its shell, in a shell tab).
        #[cfg_attr(not(windows), allow(dead_code))]
        pid: Option<u32>,
    },
    Chat {
        stdin: Option<ChildStdin>,
        child: Arc<Mutex<Child>>,
    },
    /// Another coding agent over ACP; `session` once `session/new` answered.
    Acp {
        conn: Arc<acp::Conn>,
        session: Option<String>,
        /// Commonshell's note, sent ahead of the first prompt of a new conversation.
        intro: Option<String>,
        /// Runs inside the sandbox (Autonomous mode, see `sandbox`).
        sandboxed: bool,
    },
}

struct Session {
    info: SessionInfo,
    /// A title request is in flight.
    naming: bool,
    proc: Option<Proc>,
    /// Bumped on every (re)start; output from an older process is dropped.
    generation: u64,
    log: Vec<ChatItem>,
    scrollback: VecDeque<u8>,
    pty_total: u64,
    size: PtySize,
    /// The terminal as drawn, to see prompts without a view open.
    screen: Screen,
    /// Lessons noticed in the last turn, offered with the next message (`observe`).
    lessons: Vec<String>,
    /// The agent process found running in a shell tab (see `info.cli_agent`).
    cli: Option<CliRun>,
    /// Allowed, for this run of the app, to start in the home folder.
    home_ok: bool,
    /// Claude's limit ended the last turn; cleared by the next message.
    limit: Option<chat::Limit>,
    /// When the limit Claude last reported as used up resets.
    limit_resets_at: Option<i64>,
}

impl Session {
    fn bump(&mut self) -> u64 {
        self.info.rev += 1;
        self.info.rev
    }
}

/// Claude Code, Kiro or Antigravity, started by hand in a shell tab.
#[derive(Debug, Clone)]
struct CliRun {
    pid: i32,
    started: std::time::SystemTime,
    cwd: PathBuf,
}

struct Inner {
    /// Appended to Claude's system prompt in every session (set by the app).
    note: Option<String>,
    /// Launch setup for agent sessions (set by the app).
    agent: Option<AgentSetup>,
    /// Extra `claude` arguments for tabs that aren't agent sessions (set by
    /// the app: settings that save tokens).
    plain_args: Vec<String>,
    /// `claude` arguments for CSPA's workers, with the gate hook (set by the
    /// app). Without them no worker starts.
    worker_args: Option<Vec<String>>,
    /// The `cs` program, for helpers it runs (Codex's chat bridge). Set by
    /// the app; otherwise this program if it is `cs`, or `cs` on PATH.
    cs: Option<std::path::PathBuf>,
    settings: Settings,
    sessions: Vec<Session>,
    recent: Vec<RecentSession>,
    active: Option<String>,
    /// Where new worktrees go, when not the usual place (tests).
    worktree_root: Option<PathBuf>,
}

impl Inner {
    fn get(&mut self, id: &str) -> Result<&mut Session> {
        self.sessions
            .iter_mut()
            .find(|s| s.info.id == id)
            .ok_or_else(|| anyhow!("no session {id}"))
    }
}

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Mutex<Inner>>,
    sink: Sink,
    state_file: PathBuf,
    /// Only the desktop app manages power (see `enable_power`).
    power: Arc<Mutex<Option<power::KeepAwake>>>,
    has_phone: Arc<std::sync::atomic::AtomicBool>,
    /// Permission grading: learned trust and the decision log (`grade`).
    grades: Arc<Mutex<grade::Store>>,
    /// Folders chat-mode agents may start in (see `trust`).
    folders: Arc<Mutex<trust::Folders>>,
    /// Files the person made or uploaded in each session's Files panel.
    made: Arc<Mutex<made::Made>>,
    /// Where the API key for agents' tasks comes from (see `tasks`).
    agent_key: Arc<Mutex<Option<tasks::KeyFn>>>,
}

impl Manager {
    /// Load settings and saved tabs from `state_dir`. Saved tabs come back
    /// stopped; [`Manager::ensure`] starts one when it is shown.
    pub fn open(state_dir: PathBuf, sink: Sink) -> Result<Self> {
        let state_file = state_dir.join("sessions.json");
        let saved = load_state(&state_file);
        let mode = saved.settings.mode;
        let agent_work = tasks::work_dir(&state_dir);
        let permissions = saved.settings.permissions;
        let sessions = saved
            .sessions
            .into_iter()
            .map(|s| {
                new_session(SessionInfo {
                    id: s.id,
                    title: s.title,
                    title_source: s.title_source,
                    mode: if s.shell || s.custom_command.is_some() {
                        Mode::Terminal
                    } else if s.gated || Path::new(&s.cwd).starts_with(&agent_work) {
                        Mode::Chat
                    } else {
                        mode
                    },
                    cwd: s.cwd,
                    status: Status::Stopped,
                    // Claude tabs from before every tab had memory get it too.
                    agent: s.agent || (!s.shell && s.custom_command.is_none()),
                    shell: s.shell,
                    prompt: None,
                    engine: s.engine,
                    engine_session: s.engine_session,
                    worktree: s.worktree,
                    cli_agent: None,
                    claude_agent: s.claude_agent,
                    custom_command: s.custom_command,
                    gated: s.gated,
                    rev: 0,
                })
            })
            .collect();
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                note: None,
                plain_args: Vec::new(),
                worker_args: None,
                cs: None,
                agent: None,
                settings: saved.settings,
                sessions,
                recent: saved.recent,
                active: saved.active,
                worktree_root: None,
            })),
            sink,
            state_file,
            power: Arc::default(),
            has_phone: Arc::default(),
            grades: Arc::new(Mutex::new({
                let mut st = grade::Store::open(&state_dir);
                st.mode = permissions;
                st
            })),
            folders: Arc::new(Mutex::new(trust::Folders::open(&state_dir))),
            made: Arc::new(Mutex::new(made::Made::open(&state_dir))),
            agent_key: Arc::default(),
        })
        .inspect(Manager::spawn_title_watcher)
        .inspect(Manager::spawn_terminal_watcher)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, inner: &Inner) {
        let state = json!({
            "settings": inner.settings,
            "sessions": inner.sessions.iter().map(|s| json!({
                "id": s.info.id, "title": s.info.title, "title_source": s.info.title_source, "cwd": s.info.cwd, "agent": s.info.agent, "shell": s.info.shell,
                "engine": s.info.engine, "engine_session": s.info.engine_session, "worktree": s.info.worktree,
                "claude_agent": s.info.claude_agent, "custom_command": s.info.custom_command,
                "gated": s.info.gated,
            })).collect::<Vec<_>>(),
            "recent": inner.recent,
            "active": inner.active,
        });
        if let Err(e) = save_state(
            &self.state_file,
            &serde_json::to_vec_pretty(&state).unwrap_or_default(),
        ) {
            eprintln!("could not save sessions: {e}");
        }
    }

    /// The tab in front, as last recorded.
    pub fn active(&self) -> Option<String> {
        let inner = self.lock();
        inner
            .active
            .clone()
            .filter(|id| inner.sessions.iter().any(|s| &s.info.id == id))
    }

    /// Remember which tab is in front, so it is in front after a restart.
    pub fn set_active(&self, id: &str) -> Result<()> {
        let mut inner = self.lock();
        inner.get(id)?;
        if inner.active.as_deref() != Some(id) {
            inner.active = Some(id.to_string());
            self.save(&inner);
        }
        Ok(())
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        self.lock()
            .sessions
            .iter()
            .map(|s| s.info.clone())
            .collect()
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// Open a new tab and start the agent in it right away. Every Claude tab
    /// has learning memory (the same as [`Manager::create_agent`]).
    pub fn create(&self, cwd: Option<String>) -> Result<SessionInfo> {
        self.create_agent(cwd)
    }

    /// Open a tab running another coding agent (an `engines` id; `claude`
    /// is the same as [`Manager::create_agent`]). It gets learning memory
    /// through the MCP servers in [`AgentSetup::mcp`].
    pub fn create_engine(&self, cwd: Option<String>, engine: &str) -> Result<SessionInfo> {
        if engine == engines::CLAUDE {
            return self.create_agent(cwd);
        }
        let custom = self.lock().settings.engines.clone();
        engines::find(&custom, engine)
            .with_context(|| format!("no coding agent called {engine}"))?;
        self.create_with(cwd, true, false, Some(engine.to_string()), None, None, None)
    }

    /// The coding agents a tab can run, and which are installed here.
    pub fn engines(&self) -> Vec<engines::EngineView> {
        let custom = self.lock().settings.engines.clone();
        engines::views(&custom, spawn::login_path())
    }

    /// Open a tab running the login shell instead of Claude.
    pub fn create_shell(&self, cwd: Option<String>) -> Result<SessionInfo> {
        self.create_with(cwd, false, true, None, None, None, None)
    }

    /// Open a tab running a user-configured custom shell command.
    pub fn create_command(&self, cwd: Option<String>, command_id: &str) -> Result<SessionInfo> {
        let cmd = self
            .lock()
            .settings
            .custom_commands
            .iter()
            .find(|c| c.id == command_id)
            .cloned()
            .with_context(|| format!("no custom command called {command_id}"))?;
        if cmd.command.trim().is_empty() {
            bail!("custom command `{}` is empty", cmd.label);
        }
        let effective_cwd = cwd
            .filter(|c| !c.trim().is_empty())
            .or_else(|| cmd.cwd.filter(|c| !c.trim().is_empty()));
        self.create_with(effective_cwd, false, false, None, None, None, Some(cmd.id))
    }

    /// Open a Commonshell agent tab: Claude with learning memory (recall at
    /// start, write-back at end) wired in through [`Manager::set_agent`].
    pub fn create_agent(&self, cwd: Option<String>) -> Result<SessionInfo> {
        self.create_with(cwd, true, false, None, None, None, None)
    }

    /// Open a Commonshell agent tab running one of the Claude Code agents
    /// on this Mac (`--agent`, see [`agents`]) instead of the default one.
    pub fn create_claude_agent(&self, cwd: Option<String>, agent: &str) -> Result<SessionInfo> {
        let agent = agent.trim();
        if agent.is_empty() {
            bail!("no agent named");
        }
        self.create_with(cwd, true, false, None, None, Some(agent.to_string()), None)
    }

    /// The folders of closed sessions, latest first (a worktree's repo, not itself).
    pub fn recent_folders(&self) -> Vec<String> {
        let inner = self.lock();
        let own = inner.recent.iter().filter(|r| !r.gated);
        own.map(|r| r.worktree.as_ref().map_or_else(|| r.cwd.clone(), |w| w.repo.clone())).collect()
    }

    /// The folder a new tab opens in: the one asked for, else the default
    /// folder, else home.
    fn resolve_cwd(&self, cwd: Option<String>) -> Result<String> {
        let cwd = cwd
            .filter(|c| !c.trim().is_empty())
            .or_else(|| self.lock().settings.default_cwd.clone())
            .filter(|c| !c.trim().is_empty())
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| "/".into());
        let cwd = expand_home(cwd.trim());
        if !PathBuf::from(&cwd).is_dir() {
            bail!("folder does not exist: {cwd}");
        }
        Ok(cwd)
    }

    /// Open a new Claude tab in its own git worktree of the repo that `cwd` is
    /// in: its own branch and folder, so tabs on the same repo don't collide.
    pub fn create_worktree(&self, cwd: Option<String>) -> Result<SessionInfo> {
        let dir = self.resolve_cwd(cwd)?;
        let root = match self.lock().worktree_root.clone() {
            Some(root) => root,
            None => worktree::root()?,
        };
        let wt = worktree::create_in(&root, Path::new(&dir), &uuid::Uuid::new_v4().to_string())?;
        self.create_with(Some(wt.path.clone()), true, false, None, Some(wt), None, None)
    }

    /// Open a CSPA worker: a Claude chat that runs without asking, behind the
    /// gate hook in its arguments ([`Manager::set_worker_args`]). Its folder is
    /// one the person gave CSPA (or a worktree of it), so it isn't asked about.
    pub fn create_worker(&self, cwd: &str, title: &str) -> Result<SessionInfo> {
        if self.lock().worker_args.is_none() {
            bail!("the approval check isn't set up, so no worker can start");
        }
        let cwd = self.resolve_cwd(Some(cwd.into()))?;
        self.trust_folder(&cwd)?;
        let id = {
            let mut inner = self.lock();
            let id = uuid::Uuid::new_v4().to_string();
            inner.sessions.push(new_session(SessionInfo {
                id: id.clone(),
                title: title.into(),
                title_source: TitleSource::Manual,
                mode: Mode::Chat,
                cwd,
                status: Status::Starting,
                agent: true,
                shell: false,
                prompt: None,
                engine: None,
                engine_session: None,
                worktree: None,
                cli_agent: None,
                claude_agent: None,
                custom_command: None,
                gated: true,
                rev: 0,
            }));
            self.save(&inner);
            id
        };
        let started = self.start(&id);
        (self.sink)(SessionEvent::SessionsChanged);
        started?;
        self.info(&id).context("the worker closed at once")
    }

    /// `claude` arguments for CSPA's workers. They must carry the gate hook.
    pub fn set_worker_args(&self, args: Option<Vec<String>>) {
        self.lock().worker_args = args;
    }

    #[allow(clippy::too_many_arguments)]
    fn create_with(
        &self,
        cwd: Option<String>,
        agent: bool,
        shell: bool,
        engine: Option<String>,
        worktree: Option<worktree::Worktree>,
        claude_agent: Option<String>,
        custom_command: Option<String>,
    ) -> Result<SessionInfo> {
        let cwd = self.resolve_cwd(cwd)?;
        let info = {
            let mut inner = self.lock();
            let id = uuid::Uuid::new_v4().to_string();
            // A worktree tab is named after its repo, not the worktree's folder.
            let title = match &worktree {
                Some(w) => folder_name(&w.repo),
                None => folder_name(&cwd),
            };
            let info = SessionInfo {
                title,
                title_source: TitleSource::Folder,
                id,
                mode: if shell || custom_command.is_some() {
                    Mode::Terminal
                } else {
                    self.mode_in(&cwd, inner.settings.mode)
                },
                cwd,
                status: Status::Starting,
                agent,
                shell,
                prompt: None,
                engine,
                engine_session: None,
                worktree,
                cli_agent: None,
                claude_agent,
                custom_command,
                gated: false,
                rev: 0,
            };
            inner.sessions.push(new_session(info.clone()));
            self.save(&inner);
            info
        };
        // A failed start is shown inside the tab (and can be retried there).
        let started = self.start(&info.id);
        // The one place a new session is counted: restarts, mode switches, restored
        // and reopened tabs all go through `start` too, and are not new.
        let agent = agent_label(&info);
        count(Usage::Started { agent, memory: info.agent });
        if started.is_err() {
            count(Usage::StartFailed { agent });
        }
        (self.sink)(SessionEvent::SessionsChanged);
        Ok(self.info(&info.id).unwrap_or(info))
    }

    fn info(&self, id: &str) -> Option<SessionInfo> {
        self.lock()
            .sessions
            .iter()
            .find(|s| s.info.id == id)
            .map(|s| s.info.clone())
    }

    /// The limit that ended this session's last turn, if one did (Claude chats).
    pub fn limit(&self, id: &str) -> Option<chat::Limit> {
        self.lock().get(id).ok()?.limit.clone()
    }

    /// Open sessions whose last turn a limit ended.
    pub fn limited(&self) -> Vec<String> {
        self.lock()
            .sessions
            .iter()
            .filter(|s| s.limit.is_some())
            .map(|s| s.info.id.clone())
            .collect()
    }

    /// Latest known Claude plan-limit reset timestamp across open sessions.
    pub fn claude_limit_resets_at(&self) -> Option<i64> {
        self.lock()
            .sessions
            .iter()
            .filter_map(|s| s.limit.as_ref().and_then(|l| l.resets_at).or(s.limit_resets_at))
            .max()
    }

    /// Probe Claude Code's subscription quota via `claude -p "/usage"` without
    /// spending model tokens. Only meaningful when Claude login billing is in use.
    pub fn probe_claude_quota(&self, timeout: std::time::Duration) -> Option<chat::ClaudeQuota> {
        let settings = self.settings();
        let bin = spawn::claude_bin(&settings).ok()?;
        chat::probe_claude_usage(&bin, timeout)
    }

    /// Where paired AI agents' tasks are kept; each runs in its own folder
    /// under `work/` here (see `cs_remote::AgentServer`).
    pub fn agent_tasks_dir(&self) -> PathBuf {
        self.state_file.with_file_name("agents")
    }

    fn is_agent_task(&self, cwd: &str) -> bool {
        Path::new(cwd).starts_with(self.agent_tasks_dir().join("work"))
    }

    /// The mode a tab in `cwd` runs in. An agent's task is always a chat: its
    /// result is read from the chat log, and no one need be at a terminal.
    fn mode_in(&self, cwd: &str, global: Mode) -> Mode {
        if self.is_agent_task(cwd) { Mode::Chat } else { global }
    }

    /// Where the API key for agents' tasks comes from.
    pub fn set_agent_key(&self, key: tasks::KeyFn) {
        *self.agent_key.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
    }

    /// Environment for an agent's task; an error when it has nothing to run on.
    pub fn agent_task_env(&self) -> Result<Vec<(&'static str, String)>> {
        let settings = self.settings();
        let yolo = settings.permissions == grade::Mode::Yolo;
        let key = self.agent_key.lock().unwrap_or_else(|e| e.into_inner()).clone();
        tasks::launch_env(settings.agent_tasks.billing, key.as_ref(), yolo)
    }

    /// Start a restored tab's agent if it has not run yet.
    pub fn ensure(&self, id: &str) -> Result<()> {
        let (stopped, agent) = {
            let mut inner = self.lock();
            let info = &inner.get(id)?.info;
            (info.status == Status::Stopped, agent_label(info))
        };
        if !stopped {
            return Ok(());
        }
        count(Usage::Resumed { agent });
        self.start(id)
    }

    pub fn close(&self, id: &str) -> Result<()> {
        let (proc, closed, worktree) = {
            let mut inner = self.lock();
            let i = inner
                .sessions
                .iter()
                .position(|s| s.info.id == id)
                .ok_or_else(|| anyhow!("no session {id}"))?;
            let s = inner.sessions.remove(i);
            inner.recent.retain(|r| r.id != id);
            // A shell or custom command has no conversation to resume.
            if !s.info.shell && s.info.custom_command.is_none() {
                inner.recent.insert(
                    0,
                    RecentSession {
                        id: s.info.id.clone(),
                        title: s.info.title.clone(),
                        title_source: s.info.title_source,
                        cwd: s.info.cwd.clone(),
                        closed_at: now_secs(),
                        agent: s.info.agent,
                        engine: s.info.engine.clone(),
                        engine_session: s.info.engine_session.clone(),
                        worktree: s.info.worktree.clone(),
                        claude_agent: s.info.claude_agent.clone(),
                        gated: s.info.gated,
                    },
                );
            }
            inner.recent.truncate(RECENT_LIMIT);
            self.save(&inner);
            let on_close = inner
                .agent
                .as_ref()
                .and_then(|a| a.on_close.clone())
                .filter(|_| s.info.agent);
            let close_id = s.info.engine_session.clone().unwrap_or_else(|| s.info.id.clone());
            (s.proc, on_close.map(|f| (f, close_id, s.info.cwd.clone())), s.info.worktree.clone())
        };
        (self.sink)(SessionEvent::SessionsChanged);
        stop(proc);
        // Its worktree goes if nothing is uncommitted (the branch stays), and is
        // kept otherwise; reopening the session brings it back (see `reopen`).
        if let Some(wt) = worktree
            && let Err(e) = worktree::release(&wt)
        {
            eprintln!("couldn't tidy the worktree {}: {e:#}", wt.path);
        }
        if let Some((on_close, close_id, cwd)) = closed {
            on_close(&close_id, &cwd);
        }
        Ok(())
    }

    /// Open tabs (in tab order), then closed sessions that have a
    /// conversation, most recently active first.
    pub fn history(&self) -> Vec<HistoryEntry> {
        let (open, recent) = {
            let inner = self.lock();
            let open: Vec<SessionInfo> = inner.sessions.iter().map(|s| s.info.clone()).collect();
            (open, inner.recent.clone())
        };
        // Transcript reads happen outside the lock. Claude Code's transcript
        // is under the tab's id; another agent's conversation is its own
        // (Kiro's is read from its store; others only say they have one).
        let conversation = |id: &str, engine: Option<&str>, engine_session: Option<&str>| {
            match (engine, engine_session) {
                (None, _) => chat::first_prompt(id).map(|p| (Some(p), chat::last_active(id))),
                (Some(_), None) => None,
                (Some(engine), Some(sid)) => Some(match engine {
                    "kiro" => kiro::conversation(sid)
                        .map_or((None, None), |c| (c.first_prompt.or(c.title), c.last_active)),
                    "antigravity" => antigravity::conversation(sid)
                        .map_or((None, None), |c| (c.first_prompt, c.last_active)),
                    _ => (None, None),
                }),
            }
        };
        let mut rows: Vec<HistoryEntry> = open
            .into_iter()
            .map(|s| {
                let (preview, last_active) =
                    conversation(&s.id, s.engine.as_deref(), s.engine_session.as_deref())
                        .unwrap_or((None, None));
                HistoryEntry {
                    last_active,
                    preview,
                    status: Some(s.status),
                    open: true,
                    shell: s.shell,
                    id: s.id,
                    title: s.title,
                    cwd: s.cwd,
                    engine: s.engine,
                }
            })
            .collect();
        let mut closed: Vec<HistoryEntry> = recent
            .into_iter()
            .filter_map(|r| {
                // Nothing to resume: not listed.
                let (preview, last_active) =
                    conversation(&r.id, r.engine.as_deref(), r.engine_session.as_deref())?;
                Some(HistoryEntry {
                    last_active: last_active.or(Some(r.closed_at)),
                    preview,
                    status: None,
                    open: false,
                    shell: false,
                    id: r.id,
                    title: r.title,
                    cwd: r.cwd,
                    engine: r.engine,
                })
            })
            .collect();
        closed.sort_by_key(|e| std::cmp::Reverse(e.last_active));
        rows.extend(closed);
        rows
    }

    /// Search closed sessions for `query`: their titles, and what was said in
    /// their conversations (Claude Code transcripts, Kiro's saved chats).
    /// Newest first, at most `limit`, each with a snippet of its first match
    /// (see [`history_search`]). Read only.
    pub fn history_search(&self, query: &str, limit: usize) -> history_search::Found {
        let recent = self.lock().recent.clone();
        let claude = chat::projects_dir()
            .map(|d| history_search::claude_transcripts(&d))
            .unwrap_or_default();
        let kiro = std::env::home_dir()
            .filter(|_| recent.iter().any(|r| r.engine.as_deref() == Some("kiro")))
            .map(|h| history_search::kiro_conversations(&h.join(".kiro/sessions")))
            .unwrap_or_default();
        let agy = std::env::home_dir()
            .filter(|_| recent.iter().any(|r| r.engine.as_deref() == Some("antigravity")))
            .map(|h| history_search::antigravity_transcripts(&h.join(".gemini")))
            .unwrap_or_default();
        let mut cands: Vec<history_search::Candidate> = recent
            .into_iter()
            .filter_map(|r| {
                let file = match (r.engine.as_deref(), r.engine_session.as_deref()) {
                    (None, _) => Some((claude.get(&r.id)?.clone(), history_search::Format::Claude)),
                    (Some("kiro"), Some(sid)) => kiro
                        .get(sid)
                        .map(|p| (p.clone(), history_search::Format::Kiro)),
                    (Some("antigravity"), Some(sid)) => agy
                        .get(sid)
                        .map(|p| (p.clone(), history_search::Format::Antigravity)),
                    // Listed in history, but its conversation isn't readable here.
                    (Some(_), Some(_)) => None,
                    (Some(_), None) => return None,
                };
                let last_active = file
                    .as_ref()
                    .and_then(|(p, _)| history_search::modified(p))
                    .or(Some(r.closed_at));
                Some(history_search::Candidate {
                    id: r.id,
                    title: r.title,
                    cwd: r.cwd,
                    engine: r.engine,
                    last_active,
                    file,
                })
            })
            .collect();
        cands.sort_by_key(|c| std::cmp::Reverse(c.last_active));
        history_search::search(&cands, query, limit)
    }

    /// Bring a closed session back as a tab and resume its conversation.
    /// An already open session is returned as is.
    pub fn reopen(&self, id: &str) -> Result<SessionInfo> {
        let info = {
            let mut inner = self.lock();
            if let Ok(s) = inner.get(id) {
                return Ok(s.info.clone());
            }
            let i = inner
                .recent
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| anyhow!("no session {id}"))?;
            let r = inner.recent.remove(i);
            let info = SessionInfo {
                id: r.id,
                title: r.title,
                title_source: r.title_source,
                mode: if r.gated { Mode::Chat } else { self.mode_in(&r.cwd, inner.settings.mode) },
                cwd: r.cwd,
                status: Status::Starting,
                agent: true,
                shell: false,
                prompt: None,
                engine: r.engine,
                engine_session: r.engine_session,
                worktree: r.worktree,
                cli_agent: None,
                claude_agent: r.claude_agent,
                custom_command: None,
                gated: r.gated,
                rev: 0,
            };
            inner.sessions.push(new_session(info.clone()));
            self.save(&inner);
            info
        };
        // Its worktree was removed on close if it was clean: bring it back.
        if let Some(wt) = &info.worktree
            && let Err(e) = worktree::restore(wt)
        {
            eprintln!("couldn't bring back the worktree {}: {e:#}", wt.path);
        }
        count(Usage::Resumed { agent: agent_label(&info) });
        let _ = self.start(&info.id);
        (self.sink)(SessionEvent::SessionsChanged);
        Ok(self.info(&info.id).unwrap_or(info))
    }

    /// Remove a closed session from the list. Claude Code's transcript stays.
    pub fn forget(&self, id: &str) -> Result<()> {
        let mut inner = self.lock();
        let before = inner.recent.len();
        inner.recent.retain(|r| r.id != id);
        if inner.recent.len() == before {
            bail!("no closed session {id}");
        }
        self.save(&inner);
        Ok(())
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<()> {
        let mut inner = self.lock();
        let title = title.trim();
        if title.is_empty() {
            bail!("title is empty");
        }
        let s = inner.get(id)?;
        s.info.title = title.to_string();
        s.info.title_source = TitleSource::Manual;
        let rev = s.bump();
        self.save(&inner);
        drop(inner);
        (self.sink)(SessionEvent::Title {
            id: id.into(),
            title: title.into(),
            title_source: TitleSource::Manual,
            rev,
        });
        Ok(())
    }

    /// Apply an automatic name, unless the session has a final one by now.
    fn auto_title(&self, id: &str, title: String, source: TitleSource) {
        let mut inner = self.lock();
        if !inner.settings.auto_titles {
            return;
        }
        let Ok(s) = inner.get(id) else { return };
        let allowed = match source {
            TitleSource::Prompt => s.info.title_source == TitleSource::Folder,
            TitleSource::Generated => s.info.title_source.replaceable(),
            _ => false,
        };
        if !allowed || s.info.title == title {
            return;
        }
        s.info.title = title.clone();
        s.info.title_source = source;
        let rev = s.bump();
        self.save(&inner);
        drop(inner);
        (self.sink)(SessionEvent::Title {
            id: id.into(),
            title,
            title_source: source,
            rev,
        });
    }

    /// A chat session's first prompt: name it from the prompt now, and ask
    /// Haiku for a proper title in the background.
    fn name_from_prompt(&self, id: &str, prompt: &str) {
        let claude = {
            let mut inner = self.lock();
            let settings = inner.settings.clone();
            let Ok(s) = inner.get(id) else { return };
            if !settings.auto_titles || !s.info.title_source.replaceable() || s.naming {
                return;
            }
            s.naming = true;
            spawn::claude_bin(&settings).ok()
        };
        if let Some(t) = titles::quick_title(prompt) {
            self.auto_title(id, t, TitleSource::Prompt);
        }
        let (me, id, prompt) = (self.clone(), id.to_string(), prompt.to_string());
        thread::spawn(move || {
            if let Some(t) = claude.and_then(|bin| titles::generate(&bin, &prompt)) {
                me.auto_title(&id, t, TitleSource::Generated);
            }
            if let Ok(s) = me.lock().get(&id) {
                s.naming = false;
            }
        });
    }

    /// Background naming for sessions the chat path doesn't see: terminal tabs
    /// take the title Claude Code writes into the transcript; restored chat
    /// tabs with a conversation get one generated.
    fn spawn_title_watcher(&self) {
        let (weak, sink, state_file, power, has_phone, grades, folders, made) = (
            Arc::downgrade(&self.inner),
            self.sink.clone(),
            self.state_file.clone(),
            self.power.clone(),
            self.has_phone.clone(),
            self.grades.clone(),
            self.folders.clone(),
            self.made.clone(),
        );
        let agent_key = self.agent_key.clone();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_secs(3));
                let Some(inner) = weak.upgrade() else { return };
                let me = Manager {
                    inner,
                    sink: sink.clone(),
                    state_file: state_file.clone(),
                    power: power.clone(),
                    has_phone: has_phone.clone(),
                    grades: grades.clone(),
                    folders: folders.clone(),
                    made: made.clone(),
                    agent_key: agent_key.clone(),
                };
                let pending: Vec<(String, Mode)> = {
                    let inner = me.lock();
                    if !inner.settings.auto_titles {
                        continue;
                    }
                    inner
                        .sessions
                        .iter()
                        .filter(|s| {
                            s.info.title_source.replaceable()
                                && !s.naming
                                && !s.info.shell
                                && s.info.custom_command.is_none()
                                && s.proc.is_some()
                        })
                        .map(|s| (s.info.id.clone(), s.info.mode))
                        .collect()
                };
                for (id, mode) in pending {
                    match mode {
                        Mode::Terminal => {
                            if let Some(t) = titles::transcript_title(&id) {
                                me.auto_title(&id, t, TitleSource::Generated);
                            } else if let Some(t) = chat::first_prompt(&id)
                                .as_deref()
                                .and_then(titles::quick_title)
                            {
                                me.auto_title(&id, t, TitleSource::Prompt);
                            }
                        }
                        Mode::Chat => {
                            if let Some(p) = chat::first_prompt(&id) {
                                me.name_from_prompt(&id, &p);
                            }
                        }
                    }
                }
            }
        });
    }

    /// Terminal tabs, for viewers who read them as chat (a phone): when a menu
    /// appears or goes away on screen, and when the transcript grows.
    fn spawn_terminal_watcher(&self) {
        let weak = Arc::downgrade(&self.inner);
        let sink = self.sink.clone();
        thread::spawn(move || {
            // Each tab's transcript and how long it was last time.
            let mut transcripts: HashMap<String, (cli::Convo, PathBuf, u64)> = HashMap::new();
            let mut tick: u64 = 0;
            loop {
                thread::sleep(Duration::from_millis(300));
                let Some(inner) = weak.upgrade() else { return };
                let mut events = Vec::new();
                // Agents started by hand in shell tabs, every 1.5 s.
                if tick % 5 == 0 {
                    watch_cli(&inner, &mut events);
                }
                tick += 1;
                let running: Vec<(String, cli::Convo)> = {
                    let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
                    let mut running = Vec::new();
                    for s in inner.sessions.iter_mut() {
                        if !matches!(s.proc, Some(Proc::Pty { .. })) {
                            continue;
                        }
                        // A shell's conversation is that of an agent started by hand in it.
                        if let Some(c) = convo_of(&s.info) {
                            running.push((s.info.id.clone(), c));
                        }
                        if s.info.custom_command.is_some() {
                            continue;
                        }
                        // A plain shell has no questions or work to show, only
                        // what an agent that quit in it left behind.
                        let idle_shell = s.info.shell && s.info.cli_agent.is_none();
                        if idle_shell && !matches!(s.info.status, Status::Busy | Status::Waiting) {
                            continue;
                        }
                        let prompt = if idle_shell { None } else { s.screen.prompt() };
                        let status = if prompt.is_some() {
                            Status::Waiting
                        } else if !idle_shell && shows_work(&s.info, &s.screen.text()) {
                            Status::Busy
                        } else {
                            Status::Ready
                        };
                        let id = s.info.id.clone();
                        if prompt != s.info.prompt {
                            s.info.prompt = prompt.clone();
                            let rev = s.bump();
                            events.push(SessionEvent::Prompt {
                                id: id.clone(),
                                prompt,
                                rev,
                            });
                        }
                        if status != s.info.status {
                            s.info.status = status;
                            let rev = s.bump();
                            events.push(SessionEvent::Status {
                                id,
                                status,
                                mode: s.info.mode,
                                rev,
                            });
                        }
                    }
                    running
                };
                drop(inner);
                // Forget tabs that stopped, and ones whose conversation changed.
                transcripts.retain(|id, (convo, _, _)| running.iter().any(|(i, c)| i == id && c == convo));
                for (id, convo) in running {
                    let known = transcripts.get(&id).map(|(_, p, _)| p.clone());
                    let Some(path) = known.or_else(|| convo.path()) else {
                        continue;
                    };
                    let len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let before = transcripts.insert(id.clone(), (convo, path, len)).map(|(_, _, l)| l);
                    if before.is_some_and(|b| b != len) {
                        events.push(SessionEvent::ChatReset { id });
                    }
                }
                for e in events {
                    sink(e);
                }
            }
        });
    }

    /// Stop the agent (if running) and start it again in the current mode.
    pub fn restart(&self, id: &str) -> Result<()> {
        self.start(id)
    }

    /// Save settings. A mode change restarts every running tab in the new mode.
    /// A note appended to Claude's system prompt in sessions started from now
    /// on (the app uses it to explain the microbrowser and `cs test`).
    pub fn set_note(&self, note: Option<String>) {
        self.lock().note = note;
    }

    /// Extra `claude` arguments for Claude tabs that aren't agent sessions,
    /// from the next launch on.
    pub fn set_plain_args(&self, args: Vec<String>) {
        self.lock().plain_args = args;
    }

    /// The `cs` program (see `Inner::cs`).
    pub fn set_cs(&self, cs: std::path::PathBuf) {
        self.lock().cs = Some(cs);
    }

    fn cs_program(&self) -> Option<std::path::PathBuf> {
        if let Some(cs) = self.lock().cs.clone() {
            return Some(cs);
        }
        std::env::current_exe()
            .ok()
            .filter(|e| e.file_stem().is_some_and(|s| s == "cs"))
            .or_else(|| engines::resolve("cs", spawn::login_path()))
    }

    /// How agent sessions launch (see [`Manager::create_agent`]). Applies to
    /// agent sessions started from now on.
    pub fn set_agent(&self, setup: Option<AgentSetup>) {
        self.lock().agent = setup;
    }

    /// Start applying `keep_awake` (the desktop app calls this once).
    pub fn enable_power(&self) {
        let on = self.wants_awake();
        let mut slot = self.power.lock().unwrap_or_else(|e| e.into_inner());
        slot.get_or_insert_with(power::KeepAwake::default).set(on);
    }

    /// Whether a phone is paired. Keeping the Mac awake is only for phones,
    /// so with none paired the Mac sleeps as usual.
    pub fn set_has_phone(&self, paired: bool) {
        if self
            .has_phone
            .swap(paired, std::sync::atomic::Ordering::SeqCst)
            != paired
        {
            self.apply_power();
        }
    }

    fn wants_awake(&self) -> bool {
        self.settings().keep_awake && self.has_phone.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether this Mac is being kept awake right now.
    pub fn keeping_awake(&self) -> bool {
        self.power
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|k| k.is_on())
    }

    fn apply_power(&self) {
        let on = self.wants_awake();
        if let Some(k) = self
            .power
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            k.set(on);
        }
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        self.grades.lock().unwrap_or_else(|e| e.into_inner()).mode = settings.permissions;
        let result = self.set_settings_inner(settings);
        self.apply_power();
        result
    }

    fn set_settings_inner(&self, settings: Settings) -> Result<()> {
        let to_restart: Vec<String> = {
            let mut inner = self.lock();
            let mode_changed = inner.settings.mode != settings.mode;
            // Turning Yolo on or off changes launch flags (Claude's permission
            // mode, Kiro's trust): idle tabs restart with them, resuming their
            // conversation. Working tabs keep going; Commonshell's grading
            // already answers their requests the new way.
            let yolo_changed = (inner.settings.permissions == grade::Mode::Yolo)
                != (settings.permissions == grade::Mode::Yolo);
            inner.settings = settings;
            self.save(&inner);
            if !mode_changed && !yolo_changed {
                return Ok(());
            }
            let restart_when: &[Status] = if mode_changed {
                &[Status::Starting, Status::Ready, Status::Busy, Status::Waiting]
            } else {
                &[Status::Ready]
            };
            inner
                .sessions
                .iter()
                // An agent's task is always a chat, so Chat/Terminal mode changes
                // leave it be; turning Yolo on or off changes its launch flags.
                .filter(|s| yolo_changed || !self.is_agent_task(&s.info.cwd))
                .filter(|s| {
                    !s.info.shell
                        && s.info.custom_command.is_none()
                        && restart_when.contains(&s.info.status)
                })
                .map(|s| s.info.id.clone())
                .collect()
        };
        let mut first_err = None;
        for id in to_restart {
            if let Err(e) = self.start(&id) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Terminal mode: keystrokes from the view.
    pub fn write(&self, id: &str, data: &[u8]) -> Result<()> {
        let mut inner = self.lock();
        match &mut inner.get(id)?.proc {
            Some(Proc::Pty { writer, .. }) => {
                writer.write_all(data)?;
                writer.flush()?;
                Ok(())
            }
            _ => bail!("session is not running in terminal mode"),
        }
    }

    pub fn pty_screen(&self, id: &str) -> Result<PtyScreen> {
        let mut inner = self.lock();
        let s = inner.get(id)?;
        Ok(PtyScreen { text: s.screen.text(), cols: s.size.cols, rows: s.size.rows })
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        let mut inner = self.lock();
        let s = inner.get(id)?;
        s.size = PtySize {
            rows: rows.max(2),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        };
        s.screen.resize(s.size.rows, s.size.cols);
        if let Some(Proc::Pty { master, .. }) = &s.proc {
            master.resize(s.size).map_err(|e| anyhow!("{e}"))?;
        }
        Ok(())
    }

    pub fn pty_snapshot(&self, id: &str) -> Result<PtySnapshot> {
        let mut inner = self.lock();
        let s = inner.get(id)?;
        let (a, b) = s.scrollback.as_slices();
        let data = base64::engine::general_purpose::STANDARD.encode([a, b].concat());
        Ok(PtySnapshot {
            data,
            offset: s.pty_total,
        })
    }

    /// Chat mode: send a user message.
    pub fn send(&self, id: &str, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            bail!("message is empty");
        }
        // A new conversation with another coding agent starts with recall
        // (computed before taking the lock: it searches the ledger).
        let recall = {
            let mut inner = self.lock();
            let recall = inner.agent.as_ref().and_then(|a| a.recall.clone());
            let s = inner.get(id)?;
            let first = matches!(&s.proc, Some(Proc::Acp { intro: Some(_), .. }));
            recall.filter(|_| first).map(|f| (f, s.info.cwd.clone()))
        };
        let recalled = recall.and_then(|(f, cwd)| f(&cwd, text));
        let mut inner = self.lock();
        let s = inner.get(id)?;
        let offered =
            (!s.lessons.is_empty()).then(|| observe::offer(&std::mem::take(&mut s.lessons)));
        let content = match &offered {
            Some(o) => format!("{o}\n\n{text}"),
            None => text.to_string(),
        };
        let line =
            json!({"type": "user", "message": {"role": "user", "content": content}}).to_string();
        if matches!(s.proc, Some(Proc::Pty { .. })) && s.info.prompt.is_some() {
            // Enter would pick whatever the menu has selected.
            bail!("The agent is asking something on screen; answer that first");
        }
        if let Some(Proc::Pty { writer, .. }) = &mut s.proc {
            // Terminal mode (from a phone): type it in as a paste, then Enter
            // a moment later, so the text arrives whole and is sent.
            writer.write_all(format!("\x1b[200~{text}\x1b[201~").as_bytes())?;
            writer.flush()?;
            drop(inner);
            let me = self.clone();
            let id = id.to_string();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(150));
                let _ = me.write(&id, b"\r");
            });
            return Ok(());
        }
        if let Some(Proc::Acp {
            conn,
            session,
            intro,
            ..
        }) = &mut s.proc
        {
            let session = session.clone().context("the agent is still starting")?;
            let mut prompt = Vec::new();
            if let Some(note) = intro.take() {
                prompt.push(json!({"type": "text", "text": note}));
            }
            if let Some(digest) = recalled.filter(|d| !d.trim().is_empty()) {
                prompt.push(json!({"type": "text", "text": digest}));
            }
            if let Some(o) = &offered {
                prompt.push(json!({"type": "text", "text": o}));
            }
            prompt.push(json!({"type": "text", "text": text}));
            let (me, sid, generation) = (self.clone(), id.to_string(), s.generation);
            conn.request_then(
                "session/prompt",
                json!({"sessionId": session, "prompt": prompt}),
                move |reply| me.acp_turn_done(&sid, generation, reply),
            )?;
        } else {
            let Some(Proc::Chat {
                stdin: Some(stdin), ..
            }) = &mut s.proc
            else {
                bail!("session is not running in chat mode");
            };
            writeln!(stdin, "{line}")
                .and_then(|_| stdin.flush())
                .context("claude is not reading input")?;
        }
        let item = ChatItem::User {
            text: text.to_string(),
        };
        s.log.push(item.clone());
        s.limit = None;
        s.limit_resets_at = None;
        s.info.status = Status::Busy;
        let rev = s.bump();
        let (seq, mode) = (s.log.len() - 1, s.info.mode);
        (self.sink)(SessionEvent::Chat {
            id: id.into(),
            seq,
            item,
        });
        (self.sink)(SessionEvent::Status {
            id: id.into(),
            status: Status::Busy,
            mode,
            rev,
        });
        drop(inner);
        self.name_from_prompt(id, text);
        Ok(())
    }

    /// Answer a permission request shown in chat mode.
    pub fn respond(&self, id: &str, request_id: &str, decision: Decision) -> Result<()> {
        let mut inner = self.lock();
        let s = inner.get(id)?;
        let seq = s
            .log
            .iter()
            .position(|i| matches!(i, ChatItem::Permission { request_id: r, decision: None, .. } if r == request_id))
            .ok_or_else(|| anyhow!("no open permission request {request_id}"))?;
        let ChatItem::Permission {
            input, suggestions, ..
        } = &s.log[seq]
        else {
            unreachable!()
        };
        if let Some(Proc::Acp { conn, .. }) = &s.proc {
            // The JSON-RPC id of the agent's request, kept as JSON text.
            let rid: serde_json::Value =
                serde_json::from_str(request_id).context("bad request id")?;
            conn.respond(&rid, acp::permission_outcome(Some(decision), suggestions))?;
        } else {
            let reply =
                chat::permission_response(request_id, decision, input, suggestions).to_string();
            let Some(Proc::Chat {
                stdin: Some(stdin), ..
            }) = &mut s.proc
            else {
                bail!("session is not running in chat mode");
            };
            writeln!(stdin, "{reply}")
                .and_then(|_| stdin.flush())
                .context("claude is not reading input")?;
        }
        if let ChatItem::Permission { decision: d, .. } = &mut s.log[seq] {
            *d = Some(decision);
        }
        self.grades
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .answered(
                id,
                request_id,
                match decision {
                    Decision::Allow => grade::Answer::Allow,
                    Decision::AllowSession => grade::Answer::AllowAlways,
                    Decision::Deny => grade::Answer::Deny,
                },
            );
        let item = s.log[seq].clone();
        let still_waiting = s
            .log
            .iter()
            .any(|i| matches!(i, ChatItem::Permission { decision: None, .. }));
        if !still_waiting {
            s.info.status = Status::Busy;
            s.bump();
        }
        let (status, mode, rev) = (s.info.status, s.info.mode, s.info.rev);
        (self.sink)(SessionEvent::ChatUpdate {
            id: id.into(),
            seq,
            item,
        });
        (self.sink)(SessionEvent::Status {
            id: id.into(),
            status,
            mode,
            rev,
        });
        Ok(())
    }

    /// Stop what Claude is doing (what it did so far stays); a new message
    /// can follow right away. Chat mode sends Claude Code's interrupt
    /// request; terminal mode presses Esc, as a person would.
    pub fn interrupt(&self, id: &str) -> Result<()> {
        let mut inner = self.lock();
        let s = inner.get(id)?;
        let busy = matches!(s.info.status, Status::Busy | Status::Waiting);
        // Ctrl-C would quit an agent started by hand in a shell.
        let key: &[u8] = if (s.info.shell && s.info.cli_agent.is_none()) || s.info.custom_command.is_some() {
            b"\x03"
        } else {
            b"\x1b"
        };
        match &mut s.proc {
            Some(Proc::Pty { writer, .. }) => {
                writer.write_all(key)?;
                writer.flush()?;
                return Ok(());
            }
            Some(Proc::Acp {
                conn,
                session: Some(session),
                ..
            }) => {
                if !busy {
                    return Ok(());
                }
                conn.notify("session/cancel", json!({"sessionId": session}))?;
                // Permission questions it was waiting on are answered "cancelled".
                for i in &s.log {
                    if let ChatItem::Permission {
                        request_id,
                        decision: None,
                        ..
                    } = i
                        && let Ok(rid) = serde_json::from_str::<serde_json::Value>(request_id)
                    {
                        let _ = conn.respond(&rid, acp::permission_outcome(None, &[]));
                    }
                }
            }
            Some(Proc::Chat {
                stdin: Some(stdin), ..
            }) => {
                if !busy {
                    return Ok(());
                }
                let request = json!({
                    "type": "control_request",
                    "request_id": uuid::Uuid::new_v4().to_string(),
                    "request": {"subtype": "interrupt"},
                });
                writeln!(stdin, "{request}")
                    .and_then(|_| stdin.flush())
                    .context("claude is not reading input")?;
            }
            _ => bail!("session is not running"),
        }
        // Questions it was waiting on no longer apply.
        let open: Vec<usize> = s
            .log
            .iter()
            .enumerate()
            .filter(|(_, i)| matches!(i, ChatItem::Permission { decision: None, .. }))
            .map(|(n, _)| n)
            .collect();
        for seq in open {
            if let ChatItem::Permission {
                decision,
                request_id,
                ..
            } = &mut s.log[seq]
            {
                *decision = Some(Decision::Deny);
                self.grades
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .dropped(id, request_id);
            }
            let item = s.log[seq].clone();
            (self.sink)(SessionEvent::ChatUpdate {
                id: id.into(),
                seq,
                item,
            });
        }
        push_item(
            &self.sink,
            s,
            ChatItem::Notice {
                text: "Stopped.".into(),
            },
        );
        Ok(())
    }

    /// Terminal mode: pick option `key` ("1", "2", …) of the menu on screen
    /// the way a person would, moving with the arrow keys and pressing Enter;
    /// "esc" dismisses it. Only menus can be answered this way, not typed into.
    pub fn answer(&self, id: &str, key: &str) -> Result<()> {
        let asked_home = {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            let pending = s.proc.is_none()
                && s.info.prompt.as_ref().is_some_and(|p| p.question == trust::HOME_QUESTION);
            if pending {
                if key != trust::HOME_ONCE && key != trust::HOME_ALWAYS {
                    bail!("open a project folder in a new tab instead");
                }
                s.home_ok = true;
                if key == trust::HOME_ALWAYS {
                    inner.settings.allow_home = true;
                    self.save(&inner);
                }
            }
            pending
        };
        if asked_home {
            return self.start(id);
        }
        let asked_trust = {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            let pending = s.proc.is_none()
                && s.info.prompt.as_ref().is_some_and(|p| p.question == trust::QUESTION);
            if pending {
                s.info.prompt = None;
                let rev = s.bump();
                (self.sink)(SessionEvent::Prompt { id: id.into(), prompt: None, rev });
                if key != trust::YES {
                    s.info.status = Status::Exited;
                    s.bump();
                    push_item(
                        &self.sink,
                        s,
                        ChatItem::Notice {
                            text: "Not started: this folder isn't trusted. Restart to be asked again.".into(),
                        },
                    );
                }
                Some(s.info.cwd.clone())
            } else {
                None
            }
        };
        if let Some(cwd) = asked_trust {
            if key != trust::YES {
                self.emit_status(id);
                return Ok(());
            }
            self.trust_folder(&cwd)?;
            return self.start(id);
        }
        let keys: Vec<&[u8]> = {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            let prompt = s
                .info
                .prompt
                .as_ref()
                .ok_or_else(|| anyhow!("nothing to answer"))?;
            if key == "esc" {
                vec![b"\x1b"]
            } else {
                let target = prompt
                    .options
                    .iter()
                    .position(|o| o.key == key)
                    .ok_or_else(|| anyhow!("no option {key:?}"))?;
                let step: &[u8] = if target > prompt.selected {
                    b"\x1b[B"
                } else {
                    b"\x1b[A"
                };
                let mut keys = vec![step; target.abs_diff(prompt.selected)];
                keys.push(b"\r");
                keys
            }
        };
        for (n, k) in keys.iter().enumerate() {
            if n > 0 {
                // One keypress at a time, as typed.
                thread::sleep(Duration::from_millis(60));
            }
            self.write(id, k)?;
        }
        Ok(())
    }

    /// The conversation as chat items. In terminal mode (or before a chat
    /// process has run) it comes from Claude Code's transcript, so a phone can
    /// read any session.
    /// The latest part of a conversation, reading at most `max_bytes` of the
    /// transcript. Returns the items and whether earlier ones were left out.
    pub fn chat_log_tail(&self, id: &str, max_bytes: u64) -> Result<(Vec<ChatItem>, bool)> {
        Ok(match self.live_log(id)? {
            (Some(items), _) => (items, false),
            (None, convo) => convo.and_then(|c| c.load_tail(max_bytes)).unwrap_or_default(),
        })
    }

    pub fn chat_log(&self, id: &str) -> Result<Vec<ChatItem>> {
        Ok(match self.live_log(id)? {
            (Some(items), _) => items,
            (None, convo) => convo.map(|c| c.load()).unwrap_or_default(),
        })
    }

    /// The working folder of a closed session still in Recent, if present.
    pub fn recent_cwd(&self, id: &str) -> Option<String> {
        self.lock().recent.iter().find(|r| r.id == id).map(|r| r.cwd.clone())
    }

    /// A closed session's saved conversation (from Claude Code's transcript,
    /// Kiro's chat, or Antigravity's transcript), if still in Recent.
    pub fn closed_chat_log(&self, id: &str) -> Vec<ChatItem> {
        let convo = {
            let inner = self.lock();
            inner.recent.iter().find(|r| r.id == id).and_then(|r| match r.engine.as_deref() {
                Some("kiro") => r.engine_session.clone().map(cli::Convo::Kiro),
                Some("antigravity") => r.engine_session.clone().map(cli::Convo::Antigravity),
                _ => Some(cli::Convo::Claude(r.id.clone())),
            })
        };
        convo.map(|c| c.load()).unwrap_or_default()
    }

    /// A chat-mode tab's own log, or else where its conversation is saved:
    /// Claude Code's transcript, Kiro's chat, or the one an agent started by
    /// hand in a shell writes.
    fn live_log(&self, id: &str) -> Result<(Option<Vec<ChatItem>>, Option<cli::Convo>)> {
        let mut inner = self.lock();
        let s = inner.get(id)?;
        let never_ran = s.log.is_empty() && s.info.status == Status::Stopped;
        let live = !s.info.shell
            && s.info.custom_command.is_none()
            && s.info.mode == Mode::Chat
            && !never_ran;
        Ok((live.then(|| s.log.clone()), convo_of(&s.info)))
    }

    /// The files this session read, edited, wrote or referred to, and the
    /// ones the person made or uploaded in its Files panel, newest first,
    /// with their git state (see [`files`]). Never the rest of the folder.
    pub fn files(&self, id: &str) -> Result<Vec<files::TouchedFile>> {
        let cwd = self.lock().get(id)?.info.cwd.clone();
        let made = self.made_files(id);
        Ok(files::touched(&self.chat_log(id)?, Path::new(&cwd), &made))
    }

    /// [`Manager::files`] without git state: what the Files panel searches.
    pub fn files_plain(&self, id: &str) -> Result<Vec<files::TouchedFile>> {
        let cwd = self.lock().get(id)?.info.cwd.clone();
        let made = self.made_files(id);
        Ok(files::touched_with(&self.chat_log(id)?, Path::new(&cwd), &made))
    }

    fn made(&self) -> MutexGuard<'_, made::Made> {
        self.made.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn made_files(&self, id: &str) -> Vec<String> {
        self.made().of(id)
    }

    /// The person made, uploaded or saved `paths` (absolute) in the session's
    /// Files panel: they are the session's files from now on. A folder counts
    /// by the files in it.
    pub fn note_made(&self, id: &str, paths: &[String]) {
        let mut files = Vec::new();
        for p in paths {
            let path = Path::new(p);
            if path.is_dir() {
                let walk = ignore::WalkBuilder::new(path).hidden(false).build();
                files.extend(
                    walk.flatten()
                        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
                        .take(200)
                        .map(|e| e.path().display().to_string()),
                );
            } else {
                files.push(p.clone());
            }
        }
        self.made().add(id, &files);
    }

    /// The person renamed `from` to `to` (absolute): the session's files
    /// under it are listed at their new place.
    pub fn note_renamed(&self, id: &str, from: &str, to: &str) {
        let mut moved: Vec<String> = self
            .files_plain(id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| {
                if f.path == from {
                    Some(to.to_string())
                } else {
                    f.path
                        .strip_prefix(&format!("{from}/"))
                        .map(|rest| format!("{to}/{rest}"))
                }
            })
            .collect();
        if moved.is_empty() && Path::new(to).is_file() {
            moved.push(to.to_string());
        }
        self.made().renamed(id, from, to, &moved);
    }

    /// The person deleted `paths` (absolute): files they made there go.
    pub fn note_deleted(&self, id: &str, paths: &[String]) {
        self.made().deleted(id, paths);
    }

    /// One file this session touched: content and git diff. Others are refused.
    pub fn file_view(&self, id: &str, path: &str) -> Result<files::FileView> {
        let cwd = self.lock().get(id)?.info.cwd.clone();
        files::view(&self.chat_log(id)?, Path::new(&cwd), id, path)
    }

    /// The session's folder.
    pub fn cwd(&self, id: &str) -> Result<PathBuf> {
        Ok(PathBuf::from(&self.lock().get(id)?.info.cwd))
    }

    /// Tell every view of the session that its files changed.
    pub fn files_changed(&self, id: &str) {
        (self.sink)(SessionEvent::Files { id: id.to_string() });
    }

    /// Stop every agent (app shutdown).
    pub fn shutdown(&self) {
        if let Some(k) = self.power.lock().unwrap_or_else(|e| e.into_inner()).take() {
            k.set(false);
        }
        let procs: Vec<Proc> = {
            let mut inner = self.lock();
            inner
                .sessions
                .iter_mut()
                .filter_map(|s| {
                    s.generation = next_run();
                    s.proc.take()
                })
                .collect()
        };
        for p in procs {
            stop(Some(p));
        }
    }

    /// (Re)start a session's agent in the current global mode.
    fn start(&self, id: &str) -> Result<()> {
        let old = {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            s.generation = next_run();
            s.proc.take()
        };
        stop(old);

        let (settings, cwd, size, generation, shell, custom_command, home_ok) = {
            let mut inner = self.lock();
            let mut settings = inner.settings.clone();
            let s = inner.get(id)?;
            if let Some(a) = &s.info.claude_agent {
                settings.agent = Some(a.clone());
            }
            settings.mode = self.mode_in(&s.info.cwd, settings.mode);
            if self.is_agent_task(&s.info.cwd) {
                tasks::task_permissions(&mut settings);
            }
            if s.info.gated {
                // The gate hook decides, so Claude itself never asks; a hook
                // blocks even then. Always a chat: no one need be at it.
                settings.mode = Mode::Chat;
                settings.permissions = grade::Mode::Yolo;
            }
            s.info.mode = if s.info.shell || s.info.custom_command.is_some() {
                Mode::Terminal
            } else {
                settings.mode
            };
            s.info.status = Status::Starting;
            s.bump();
            // A menu left by the old process (or a trust question) no longer applies.
            if s.info.prompt.is_some() {
                s.info.prompt = None;
                let rev = s.bump();
                (self.sink)(SessionEvent::Prompt { id: id.into(), prompt: None, rev });
            }
            (
                settings,
                s.info.cwd.clone(),
                s.size,
                s.generation,
                s.info.shell,
                s.info.custom_command.clone(),
                s.home_ok,
            )
        };
        self.emit_status(id);
        if let Some(cmd_id) = custom_command {
            let bin = spawn::login_shell();
            let launched = settings
                .custom_commands
                .iter()
                .find(|c| c.id == cmd_id)
                .cloned()
                .with_context(|| format!("custom command `{cmd_id}` is no longer configured"))
                .and_then(|cmd| {
                    if cmd.command.trim().is_empty() {
                        bail!("custom command `{}` is empty", cmd.label);
                    }
                    self.launch_pty(
                        id,
                        generation,
                        &bin,
                        &spawn::shell_command_args(&cmd.command),
                        &spawn::usable_cwd(&cwd),
                        size,
                    )
                });
            if let Err(e) = &launched {
                let mut inner = self.lock();
                if let Ok(s) = inner.get(id) {
                    s.info.status = Status::Exited;
                    s.bump();
                    let msg = format!("\x1b[31mCould not start custom command: {e:#}\x1b[0m\r\n");
                    push_pty(&self.sink, s, msg.as_bytes());
                }
                drop(inner);
                self.emit_status(id);
            }
            return launched;
        }
        if shell {
            let bin = spawn::login_shell();
            let launched = self.launch_pty(
                id,
                generation,
                &bin,
                &spawn::shell_tab_args(),
                &spawn::usable_cwd(&cwd),
                size,
            );
            if let Err(e) = &launched {
                let mut inner = self.lock();
                if let Ok(s) = inner.get(id) {
                    s.info.status = Status::Exited;
                    s.bump();
                    let msg = format!(
                        "\x1b[31mCould not start {}: {e:#}\x1b[0m\r\n",
                        bin.display()
                    );
                    push_pty(&self.sink, s, msg.as_bytes());
                }
                drop(inner);
                self.emit_status(id);
            }
            return launched;
        }

        let engine = self.lock().get(id)?.info.engine.clone();
        if !settings.allow_home && !home_ok && trust::is_home(&spawn::usable_cwd(&cwd)) {
            let agent = match &engine {
                Some(e) => engines::find(&settings.engines, e).map_or_else(|| e.clone(), |e| e.label),
                None => "Claude".into(),
            };
            let prompt = trust::home_prompt(&agent);
            let mut inner = self.lock();
            let s = inner.get(id)?;
            s.info.prompt = Some(prompt.clone());
            s.info.status = Status::Waiting;
            let rev = s.bump();
            drop(inner);
            (self.sink)(SessionEvent::Prompt { id: id.into(), prompt: Some(prompt), rev });
            self.emit_status(id);
            return Ok(());
        }
        if settings.mode == Mode::Chat && !self.folder_trusted(&cwd) {
            let agent = match &engine {
                Some(e) => engines::find(&settings.engines, e).map_or_else(|| e.clone(), |e| e.label),
                None => "Claude".into(),
            };
            let prompt = trust::prompt(&spawn::usable_cwd(&cwd).display().to_string(), &agent);
            let mut inner = self.lock();
            let s = inner.get(id)?;
            s.info.prompt = Some(prompt.clone());
            s.info.status = Status::Waiting;
            let rev = s.bump();
            drop(inner);
            (self.sink)(SessionEvent::Prompt { id: id.into(), prompt: Some(prompt), rev });
            self.emit_status(id);
            return Ok(());
        }
        if let Some(engine) = engine {
            return self.start_engine(id, generation, &settings, &cwd, size, &engine);
        }

        let resume = spawn::should_resume(id);
        let (note, agent, gated, worker_args) = {
            let mut inner = self.lock();
            let info = &inner.get(id)?.info;
            let (is_agent, gated) = (info.agent, info.gated);
            (inner.note.clone(), inner.agent.clone().filter(|_| is_agent), gated, inner.worker_args.clone())
        };
        let note = match (&note, &agent) {
            (Some(n), Some(a)) => Some(format!("{n}\n\n{}", a.note)),
            (None, Some(a)) => Some(a.note.clone()),
            (n, None) => n.clone(),
        };
        let launched = spawn::claude_bin(&settings).and_then(|bin| {
            let mut env = if self.is_agent_task(&cwd) { self.agent_task_env()? } else { Vec::new() };
            if gated {
                // The gate allows writes under this folder only. Fixed here, so
                // a `cd` in the session doesn't widen it.
                env.push((GATE_ROOT, spawn::usable_cwd(&cwd).display().to_string()));
                env.push((spawn::ENV_SCRUB, "0".into()));
            }
            let mut args =
                spawn::claude_args_with(settings.mode, id, resume, &settings, note.as_deref());
            if gated {
                args.extend(worker_args.context("the approval check isn't set up, so this worker can't start")?);
                args.extend(spawn::pin_model_and_effort(&args));
            } else if let Some(a) = &agent {
                args.extend(a.args.iter().cloned());
                args.extend(spawn::pin_model_and_effort(&args));
            } else {
                // Agent sessions carry these in their own settings file.
                args.extend(self.lock().plain_args.iter().cloned());
            }
            let cwd = spawn::usable_cwd(&cwd);
            match settings.mode {
                Mode::Terminal => self.launch_pty(id, generation, &bin, &args, &cwd, size),
                Mode::Chat => self.launch_chat(id, generation, &bin, &args, &cwd, &env),
            }
        });
        if launched.is_ok()
            && let Some(dir) = self.state_file.parent()
        {
            note_claude_tab(dir, id);
        }
        if let Err(e) = &launched {
            let mut inner = self.lock();
            if let Ok(s) = inner.get(id) {
                s.info.status = Status::Exited;
                s.bump();
                let msg = format!("Could not start claude: {e:#}");
                match settings.mode {
                    Mode::Chat => push_item(&self.sink, s, ChatItem::Notice { text: msg }),
                    Mode::Terminal => push_pty(
                        &self.sink,
                        s,
                        format!("\x1b[31m{msg}\x1b[0m\r\n").as_bytes(),
                    ),
                }
            }
            drop(inner);
            self.emit_status(id);
        }
        launched
    }

    fn launch_pty(
        &self,
        id: &str,
        generation: u64,
        bin: &std::path::Path,
        args: &[String],
        cwd: &std::path::Path,
        size: PtySize,
    ) -> Result<()> {
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|e| anyhow!("{e}"))?;
        let mut cmd = CommandBuilder::new(bin);
        cmd.args(args);
        cmd.cwd(cwd);
        cmd.env("PATH", spawn::login_path());
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        // Not Terminal.app's: its shell startup would save and restore sessions.
        cmd.env("TERM_PROGRAM", "Commonshell");
        cmd.env_remove("TERM_PROGRAM_VERSION");
        cmd.env_remove("TERM_SESSION_ID");
        if self.lock().settings.permissions == grade::Mode::Yolo {
            cmd.env("CS_PERMISSION_MODE", "bypassPermissions");
            // Else Claude forces default mode over `--dangerously-skip-permissions`.
            cmd.env(spawn::ENV_SCRUB, "0");
        }
        for var in spawn::PARENT_SESSION_VARS {
            cmd.env_remove(var);
        }
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| anyhow!("{e}"))?;
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().map_err(|e| anyhow!("{e}"))?;
        let writer = pair.master.take_writer().map_err(|e| anyhow!("{e}"))?;
        let killer = child.clone_killer();
        let pid = child.process_id();

        {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            if s.generation != generation {
                // Restarted again while launching; this process is already stale.
                let mut killer = killer;
                let _ = killer.kill();
                return Ok(());
            }
            s.scrollback.clear();
            s.pty_total = 0;
            s.screen = Screen::new(s.size.rows, s.size.cols);
            s.info.prompt = None;
            s.info.status = Status::Ready;
            s.bump();
            s.proc = Some(Proc::Pty {
                master: pair.master,
                writer,
                killer,
                pid,
            });
        }
        (self.sink)(SessionEvent::PtyReset { id: id.into() });
        self.emit_status(id);

        let me = self.clone();
        let sid = id.to_string();
        thread::spawn(move || {
            let mut reader = reader;
            let mut buf = [0u8; 16 * 1024];
            // Windows' ConPTY first asks where the cursor is and starts the
            // program only once answered. The tab's terminal may not be on
            // screen to answer (a tab in the background, or restored at
            // launch), so answer here, once, and keep the question from it.
            let mut asked = !cfg!(windows);
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut inner = me.lock();
                        match inner.get(&sid) {
                            Ok(s) if s.generation == generation => {
                                let mut out = &buf[..n];
                                let rest;
                                if !asked && let Some(at) = out.windows(4).position(|w| w == b"\x1b[6n") {
                                    asked = true;
                                    if let Some(Proc::Pty { writer, .. }) = &mut s.proc {
                                        let _ = writer.write_all(b"\x1b[1;1R");
                                        let _ = writer.flush();
                                    }
                                    rest = [&out[..at], &out[at + 4..]].concat();
                                    out = &rest;
                                }
                                push_pty(&me.sink, s, out)
                            }
                            _ => break,
                        }
                    }
                }
            }
        });

        let me = self.clone();
        let sid = id.to_string();
        thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code()).ok();
            let mut inner = me.lock();
            let cmd_label = inner
                .sessions
                .iter()
                .find(|s| s.info.id == sid)
                .and_then(|s| s.info.custom_command.as_deref())
                .map(|cid| {
                    inner
                        .settings
                        .custom_commands
                        .iter()
                        .find(|c| c.id == cid)
                        .map(|c| c.label.clone())
                        .unwrap_or_else(|| cid.to_string())
                });
            if let Ok(s) = inner.get(&sid)
                && s.generation == generation
            {
                s.proc = None;
                s.info.status = Status::Exited;
                s.bump();
                let what = cmd_label
                    .as_deref()
                    .unwrap_or(if s.info.shell { "shell" } else { "claude" });
                let msg = match code {
                    Some(c) => format!("\r\n\x1b[2m[{what} exited with code {c}]\x1b[0m\r\n"),
                    None => format!("\r\n\x1b[2m[{what} exited]\x1b[0m\r\n"),
                };
                push_pty(&me.sink, s, msg.as_bytes());
                drop(inner);
                me.emit_status(&sid);
            }
        });
        Ok(())
    }

    fn launch_chat(
        &self,
        id: &str,
        generation: u64,
        bin: &std::path::Path,
        args: &[String],
        cwd: &std::path::Path,
        env: &[(&str, String)],
    ) -> Result<()> {
        let history = chat::load_history(id);
        let mut command = Command::new(bin);
        crate::spawn::no_window(&mut command);
        for var in spawn::PARENT_SESSION_VARS {
            command.env_remove(var);
        }
        if self.lock().settings.permissions == grade::Mode::Yolo {
            // Else Claude forces default mode over `--dangerously-skip-permissions`.
            command.env(spawn::ENV_SCRUB, "0");
        }
        let mut child = command
            .args(args)
            .current_dir(cwd)
            .env("PATH", spawn::login_path())
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("running {}", bin.display()))?;
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;
        let stdin = child.stdin.take();
        let child = Arc::new(Mutex::new(child));

        {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            if s.generation != generation {
                stop(Some(Proc::Chat { stdin, child }));
                return Ok(());
            }
            s.log = history;
            // `system/init` only arrives with the first message, so the
            // process counts as ready as soon as it is reading stdin.
            s.info.status = Status::Ready;
            s.bump();
            s.proc = Some(Proc::Chat {
                stdin,
                child: child.clone(),
            });
        }
        (self.sink)(SessionEvent::ChatReset { id: id.into() });
        self.emit_status(id);

        let err_tail = Arc::new(Mutex::new(String::new()));
        {
            let err_tail = err_tail.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut t = err_tail.lock().unwrap_or_else(|e| e.into_inner());
                    t.push_str(&line);
                    t.push('\n');
                    if t.len() > STDERR_TAIL {
                        let cut = t.len() - STDERR_TAIL;
                        let cut = (cut..t.len())
                            .find(|&i| t.is_char_boundary(i))
                            .unwrap_or(t.len());
                        t.drain(..cut);
                    }
                }
            });
        }

        let me = self.clone();
        let sid = id.to_string();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let parsed = chat::parse_stream_line(&line);
                if parsed == chat::Parsed::default() {
                    continue;
                }
                let mut inner = me.lock();
                let Ok(s) = inner.get(&sid) else { return };
                if s.generation != generation {
                    return;
                }
                let (awaiting, turn_done, ready) =
                    (parsed.awaiting, parsed.turn_done, parsed.ready);
                s.limit_resets_at = parsed.limit_resets_at.or(s.limit_resets_at);
                if let Some(message) = parsed.limit {
                    s.limit = Some(chat::Limit {
                        message,
                        resets_at: s.limit_resets_at,
                    });
                }
                for item in parsed.items {
                    if let Some(answer) = me.grade_item(s, &item) {
                        // Answered without asking: reply to Claude, show the line.
                        if let ChatItem::Permission {
                            request_id,
                            input,
                            suggestions,
                            ..
                        } = &item
                            && let Some(Proc::Chat {
                                stdin: Some(stdin), ..
                            }) = &mut s.proc
                        {
                            let reply =
                                chat::permission_response(request_id, answer.0, input, suggestions);
                            let _ = writeln!(stdin, "{reply}").and_then(|_| stdin.flush());
                        }
                        push_answered(&me.sink, s, item, answer);
                        continue;
                    }
                    push_item(&me.sink, s, item);
                }
                // Still waiting only if a question is left for the person.
                let parsed = chat::Parsed {
                    items: Vec::new(),
                    awaiting: awaiting
                        && s.log
                            .iter()
                            .any(|i| matches!(i, ChatItem::Permission { decision: None, .. })),
                    turn_done,
                    ready,
                    ..Default::default()
                };
                if parsed.turn_done {
                    note_lessons(&me.sink, s);
                }
                let next = if parsed.awaiting {
                    Some(Status::Waiting)
                } else if parsed.turn_done
                    && matches!(s.info.status, Status::Busy | Status::Waiting)
                {
                    Some(Status::Ready)
                } else {
                    None
                };
                if let Some(status) = next {
                    s.info.status = status;
                    s.bump();
                    drop(inner);
                    me.emit_status(&sid);
                }
            }
            // stdout closed: the process is exiting.
            let code = child
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .wait()
                .ok()
                .and_then(|s| s.code());
            thread::sleep(Duration::from_millis(50)); // let stderr drain
            let mut inner = me.lock();
            if let Ok(s) = inner.get(&sid)
                && s.generation == generation
            {
                s.proc = None;
                s.info.status = Status::Exited;
                s.bump();
                let mut text = match code {
                    Some(c) => format!("Claude exited with code {c}."),
                    None => "Claude exited.".to_string(),
                };
                let tail = err_tail
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .trim()
                    .to_string();
                if !tail.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(&tail);
                }
                push_item(&me.sink, s, ChatItem::Notice { text });
                drop(inner);
                me.emit_status(&sid);
            }
        });
        Ok(())
    }

    /// Grade a permission question. `Some` when it is answered without
    /// asking (allowed or denied), with the line to show; `None` to ask.
    fn grade_item(&self, s: &Session, item: &ChatItem) -> Option<(Decision, String)> {
        let ChatItem::Permission {
            request_id,
            tool_name,
            input,
            ..
        } = item
        else {
            return None;
        };
        // ACP tool names are titles: grade by kind and raw input.
        let tool = if input.get("_kind").is_some() {
            ""
        } else {
            tool_name.as_str()
        };
        let cwd = PathBuf::from(&s.info.cwd);
        // Autonomous only where the agent is sandboxed; elsewhere it is Balanced.
        let sandboxed = matches!(
            &s.proc,
            Some(Proc::Acp {
                sandboxed: true,
                ..
            })
        );
        let d = {
            let mut st = self.grades.lock().unwrap_or_else(|e| e.into_inner());
            let mode = match st.mode {
                // A worker's gate hook has decided already.
                _ if s.info.gated => grade::Mode::Yolo,
                // Yolo never asks, an agent's task included.
                grade::Mode::Yolo => grade::Mode::Yolo,
                // Otherwise an agent's task runs G0–G3 without asking and asks only for G4–G5.
                _ if self.is_agent_task(&s.info.cwd) => grade::Mode::Task,
                grade::Mode::Autonomous if !sandboxed => grade::Mode::Balanced,
                m => m,
            };
            st.judge(&s.info.id, request_id, &cwd, tool, input, mode)
        };
        let grade = format!("{:?}", d.grade);
        match d.verdict {
            grade::Verdict::Allow => {
                let earned = if d.approvals > 0 {
                    format!(", approved {}× before", d.approvals)
                } else {
                    String::new()
                };
                Some((
                    Decision::Allow,
                    format!("Allowed {tool_name} ({grade}: {}{earned}).", d.reason),
                ))
            }
            grade::Verdict::Deny => {
                Some((Decision::Deny, format!("Denied {tool_name}: {}.", d.reason)))
            }
            grade::Verdict::Ask => None,
        }
    }

    /// Learned trust for a project, the grading stats, and recent decisions.
    pub fn permissions(&self, cwd: Option<&str>) -> serde_json::Value {
        let st = self.grades.lock().unwrap_or_else(|e| e.into_inner());
        let stats: serde_json::Map<String, serde_json::Value> = st
            .stats()
            .into_iter()
            .map(|(g, s)| (format!("{g:?}"), json!(s)))
            .collect();
        json!({
            "mode": self.settings().permissions,
            "trusted": cwd.map(|c| json!(st.trusted(c))),
            "projects": st.all_trust(),
            "stats": stats,
            "recent": st.recent(50),
        })
    }

    /// Let chat-mode agents start in `folder` (and the folders inside it).
    pub fn trust_folder(&self, folder: &str) -> Result<()> {
        let folder = spawn::usable_cwd(folder);
        self.folders
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trust(&folder)
            .with_context(|| format!("remembering that {} is trusted", folder.display()))
    }

    fn folder_trusted(&self, folder: &str) -> bool {
        let folder = spawn::usable_cwd(folder);
        self.folders.lock().unwrap_or_else(|e| e.into_inner()).trusted(&folder)
    }

    /// Forget what was learned about a kind of action in a project.
    pub fn revoke_trust(&self, cwd: &str, signature: &str) -> Result<()> {
        if !self
            .grades
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .revoke(cwd, signature)
        {
            bail!("nothing learned about {signature} there");
        }
        Ok(())
    }

    /// Start a tab's coding agent other than Claude: its terminal UI in
    /// terminal mode, ACP in chat mode.
    fn start_engine(
        &self,
        id: &str,
        generation: u64,
        settings: &Settings,
        cwd: &str,
        size: PtySize,
        engine_id: &str,
    ) -> Result<()> {
        let cwd = spawn::usable_cwd(cwd);
        let launched = engines::find(&settings.engines, engine_id)
            .with_context(|| format!("no coding agent called {engine_id}"))
            .and_then(|engine| match settings.mode {
                Mode::Terminal => {
                    let (bin, args) = engine.pty.split_first().with_context(|| {
                        format!("{} has no terminal UI; use chat mode", engine.label)
                    })?;
                    let bin = engines::resolve(bin, spawn::login_path()).with_context(|| {
                        format!("{} is not installed ({bin} not found)", engine.label)
                    })?;
                    let args = self.engine_pty_args(&engine, args);
                    match engine.id.as_str() {
                        "kiro" if args.first().map(String::as_str) == Some("chat") => {
                            // Kiro's UI picks up this tab's conversation again after a
                            // restart (of the app, the tab, or a switch from chat mode).
                            let known = self.lock().get(id)?.info.engine_session.clone();
                            let args = kiro::with_resume(&args, known.as_deref());
                            let since = chrono::Utc::now() - chrono::Duration::seconds(2);
                            self.launch_pty(id, generation, &bin, &args, &cwd, size)?;
                            if known.is_none() {
                                self.learn_kiro_session(id, generation, bin, cwd.clone(), since);
                            }
                            Ok(())
                        }
                        codex::ID => {
                            // The thread a chat-mode tab ran is a Codex session:
                            // the UI picks it up again.
                            let known = self.lock().get(id)?.info.engine_session.clone();
                            let args = codex::with_resume(&args, known.as_deref());
                            self.launch_pty(id, generation, &bin, &args, &cwd, size)
                        }
                        "antigravity" => {
                            let known = self.lock().get(id)?.info.engine_session.clone();
                            let args = antigravity::with_resume(&args, known.as_deref());
                            let since = std::time::SystemTime::now() - Duration::from_secs(2);
                            self.launch_pty(id, generation, &bin, &args, &cwd, size)?;
                            if known.is_none() {
                                self.learn_antigravity_session(id, generation, since);
                            }
                            Ok(())
                        }
                        _ => self.launch_pty(id, generation, &bin, &args, &cwd, size),
                    }
                }
                Mode::Chat => self.launch_acp(id, generation, &engine, &cwd),
            });
        if let Err(e) = &launched {
            let mut inner = self.lock();
            if let Ok(s) = inner.get(id) {
                s.info.status = Status::Exited;
                s.bump();
                let msg = format!("Could not start the agent: {e:#}");
                match settings.mode {
                    Mode::Chat => push_item(&self.sink, s, ChatItem::Notice { text: msg }),
                    Mode::Terminal => push_pty(
                        &self.sink,
                        s,
                        format!("\x1b[31m{msg}\x1b[0m\r\n").as_bytes(),
                    ),
                }
            }
            drop(inner);
            self.emit_status(id);
        }
        launched
    }

    /// A new Kiro terminal tab: find the conversation it started (Kiro saves
    /// it within seconds) and keep its id, so the tab resumes it next time.
    fn learn_kiro_session(
        &self,
        id: &str,
        generation: u64,
        bin: std::path::PathBuf,
        cwd: std::path::PathBuf,
        since: chrono::DateTime<chrono::Utc>,
    ) {
        let me = self.clone();
        let id = id.to_string();
        thread::spawn(move || {
            for _ in 0..30 {
                thread::sleep(Duration::from_secs(3));
                let saved = kiro::saved_sessions(&bin, &cwd, spawn::login_path());
                let mut inner = me.lock();
                let taken: Vec<String> =
                    inner.sessions.iter().filter_map(|s| s.info.engine_session.clone()).collect();
                let Ok(s) = inner.get(&id) else { return };
                if s.generation != generation || s.info.engine_session.is_some() {
                    return;
                }
                if let Some(found) = kiro::new_session(&saved, since, &taken) {
                    s.info.engine_session = Some(found);
                    me.save(&inner);
                    return;
                }
            }
        });
    }

    /// A new Antigravity terminal tab: watch `~/.gemini/antigravity-cli/brain`
    /// for the conversation it started and keep its id so restarts resume it.
    fn learn_antigravity_session(&self, id: &str, generation: u64, since: std::time::SystemTime) {
        let Some(brain) = antigravity::cli_brain_dir() else {
            return;
        };
        let me = self.clone();
        let id = id.to_string();
        thread::spawn(move || {
            for _ in 0..30 {
                thread::sleep(Duration::from_secs(3));
                let saved = antigravity::saved_sessions_in(&brain);
                let mut inner = me.lock();
                let taken: Vec<String> = inner
                    .sessions
                    .iter()
                    .filter_map(|s| s.info.engine_session.clone())
                    .collect();
                let Ok(s) = inner.get(&id) else { return };
                if s.generation != generation || s.info.engine_session.is_some() {
                    return;
                }
                if let Some(found) = antigravity::new_session(&saved, since, &taken) {
                    s.info.engine_session = Some(found);
                    me.save(&inner);
                    return;
                }
            }
        });
    }

    fn agent_note_and_mcp(&self) -> (String, Vec<acp::McpServer>) {
        let inner = self.lock();
        let agent = inner.agent.as_ref();
        let note = match (&inner.note, agent.map(|a| &a.note)) {
            (Some(n), Some(a)) => format!("{n}\n\n{a}"),
            (Some(n), None) => n.clone(),
            (None, Some(a)) => a.clone(),
            (None, None) => String::new(),
        };
        (note, agent.map(|a| a.mcp.clone()).unwrap_or_default())
    }

    pub fn install_antigravity_plugin(&self) -> bool {
        let (note, mcp) = self.agent_note_and_mcp();
        if note.is_empty() && mcp.is_empty() {
            return false;
        }
        let Some(config) = antigravity::config_dir() else {
            return false;
        };
        let plugin = config.join("plugins").join(antigravity::AGENT);
        if let Err(e) = antigravity::ensure_mcp_in(&config, &mcp) {
            eprintln!("Antigravity mcp_config.json not updated: {e:#}");
        }
        match antigravity::install_in(&plugin, &note, &mcp) {
            Ok(_) => true,
            Err(e) => {
                eprintln!("Antigravity plugin not written, starting without Commonshell agent: {e:#}");
                false
            }
        }
    }

    /// Terminal-mode arguments for another coding agent. Kiro and Antigravity
    /// get learning memory through their agent/plugin profiles (`--agent commonshell`);
    /// if a profile can't be written, they start as they would on their own.
    fn engine_pty_args(&self, engine: &engines::Engine, args: &[String]) -> Vec<String> {
        let yolo = self.lock().settings.permissions == grade::Mode::Yolo;
        if engine.id == "antigravity" {
            let args = antigravity::with_yolo(args, yolo);
            return if self.install_antigravity_plugin() {
                antigravity::with_agent(&args)
            } else {
                args
            };
        }
        if engine.id == codex::ID {
            return self.codex_pty_args(args, yolo);
        }
        if engine.id != "kiro" || args.first().map(String::as_str) != Some("chat") {
            return args.to_vec();
        }
        let args = &kiro::with_yolo(args, yolo);
        let (note, mcp) = self.agent_note_and_mcp();
        if note.is_empty() && mcp.is_empty() {
            return args.to_vec();
        }
        let installed = kiro::agents_dir()
            .context("no home folder")
            .and_then(|dir| kiro::install_in(&dir, &kiro::profile(&note, &mcp)));
        match installed {
            Ok(_) => kiro::with_agent(args),
            Err(e) => {
                eprintln!("Kiro agent profile not written, starting Kiro without memory: {e:#}");
                args.to_vec()
            }
        }
    }

    /// Codex's own UI as a Commonshell agent: Commonshell's MCP server, the
    /// note and recall hooks as session flags (see [`codex`]), the hooks
    /// trusted by the hashes Codex reports for them.
    fn codex_pty_args(&self, args: &[String], yolo: bool) -> Vec<String> {
        let args = codex::with_yolo(args, yolo);
        let (note, mcp) = self.agent_note_and_mcp();
        let flags = codex::agent_args(&note, &mcp);
        if flags.is_empty() {
            return args;
        }
        let Some(bin) = engines::resolve("codex", spawn::login_path()) else {
            return args;
        };
        let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
        let mut out = codex::trust_args(&bin, &flags, &cwd);
        out.extend(args);
        out
    }

    /// Chat mode for another coding agent: start it, then (on a thread) the
    /// ACP handshake, loading the earlier conversation when it can.
    fn launch_acp(
        &self,
        id: &str,
        generation: u64,
        engine: &engines::Engine,
        cwd: &std::path::Path,
    ) -> Result<()> {
        let mut argv = engine.acp.clone();
        // Codex has no ACP mode: `cs codex-acp` speaks it and drives Codex's
        // app server. Codex sandboxes its own commands (Seatbelt), so it gets
        // no Commonshell sandbox around it: macOS refuses one inside another.
        let codex_bridge = engine.id == codex::ID && argv.get(1).map(String::as_str) == Some("app-server");
        if codex_bridge {
            let bin = engines::resolve(&argv[0], spawn::login_path())
                .with_context(|| format!("Codex is not installed ({} not found)", argv[0]))?;
            let cs = self.cs_program().context("the cs program was not found")?;
            let yolo = self.lock().settings.permissions == grade::Mode::Yolo;
            // Anything after `app-server` in a custom engine (`-c model=…`)
            // goes on to Codex.
            let rest = argv[2..].to_vec();
            argv = vec![cs.display().to_string(), "codex-acp".into(), "--codex".into(), bin.display().to_string()];
            if yolo {
                argv.push("--yolo".into());
            }
            argv.extend(rest);
        }
        if engine.id == "antigravity" {
            // Yolo (Allow everything): Antigravity skips permission prompts too.
            let yolo = self.lock().settings.permissions == grade::Mode::Yolo;
            argv = antigravity::with_yolo(&argv, yolo);
            if self.install_antigravity_plugin() {
                argv = antigravity::with_agent(&argv);
            }
        }
        let first = argv.first().cloned().context("the agent has no command")?;
        argv[0] = engines::resolve(&first, spawn::login_path())
            .with_context(|| format!("{} is not installed ({first} not found)", engine.label))?
            .display()
            .to_string();
        // Autonomous mode runs the agent in a sandbox: writes only inside the
        // project. An agent that already sandboxes itself (Toolbox's kiro-cli
        // via `aim sandbox`) keeps that one: macOS refuses a second inside it.
        let sandboxed = self.lock().settings.permissions == grade::Mode::Autonomous
            && !codex_bridge
            && sandbox::available()
            && !sandbox::sandboxes_itself(std::path::Path::new(&argv[0]));
        if sandboxed {
            let home = std::env::home_dir().unwrap_or_default();
            argv = sandbox::wrap(&argv, cwd, &home);
        }
        let handler: acp::Handler = {
            let (me, sid, label) = (self.clone(), id.to_string(), engine.label.clone());
            Arc::new(move |conn, msg| me.on_acp(&sid, generation, &label, conn, msg))
        };
        let conn = acp::Conn::spawn(&argv, cwd, spawn::login_path(), handler)?;
        {
            let mut inner = self.lock();
            let s = inner.get(id)?;
            if s.generation != generation {
                conn.kill();
                return Ok(());
            }
            // Rebuilt from the agent's replay when it loads the conversation.
            s.log.clear();
            s.proc = Some(Proc::Acp {
                conn: conn.clone(),
                session: None,
                intro: None,
                sandboxed,
            });
        }
        (self.sink)(SessionEvent::ChatReset { id: id.into() });
        let (me, sid, cwd, label) = (
            self.clone(),
            id.to_string(),
            cwd.to_path_buf(),
            engine.label.clone(),
        );
        thread::spawn(move || {
            let started = me.acp_handshake(&sid, generation, &conn, &cwd);
            let mut inner = me.lock();
            let Ok(s) = inner.get(&sid) else { return };
            if s.generation != generation {
                return;
            }
            match started {
                Ok(()) => {
                    s.info.status = Status::Ready;
                    s.bump();
                }
                Err(e) => {
                    conn.kill();
                    s.proc = None;
                    s.info.status = Status::Exited;
                    s.bump();
                    push_item(
                        &me.sink,
                        s,
                        ChatItem::Notice {
                            text: format!("Could not start {label}: {e:#}"),
                        },
                    );
                }
            }
            drop(inner);
            me.emit_status(&sid);
        });
        Ok(())
    }

    /// `initialize`, then `session/load` (same conversation, when the agent
    /// can) or `session/new`. Every session gets the app's MCP servers.
    fn acp_handshake(
        &self,
        id: &str,
        generation: u64,
        conn: &Arc<acp::Conn>,
        cwd: &std::path::Path,
    ) -> Result<()> {
        let init = conn.request(
            "initialize",
            acp::initialize_params(),
            Duration::from_secs(60),
        )?;
        let can_load = init["agentCapabilities"]["loadSession"].as_bool() == Some(true);
        let (mcp, note, previous, engine_id) = {
            let mut inner = self.lock();
            let mcp = inner
                .agent
                .as_ref()
                .map(|a| a.mcp.clone())
                .unwrap_or_default();
            let note = match (&inner.note, inner.agent.as_ref().map(|a| &a.note)) {
                (Some(n), Some(a)) => Some(format!("{n}\n\n{a}")),
                (Some(n), None) => Some(n.clone()),
                (None, Some(a)) => Some(a.clone()),
                (None, None) => None,
            };
            let s = inner.get(id)?;
            (mcp, note, s.info.engine_session.clone(), s.info.engine.clone())
        };
        // Antigravity loads the note as the `commonshell` agent's system prompt
        // and runs recall hooks, so the first user message stays clean like Claude's.
        let note = if engine_id.as_deref() == Some("antigravity")
            && antigravity::plugin_dir().is_some_and(|d| d.join("agents/commonshell.md").is_file())
        {
            None
        } else {
            note
        };
        let params = |extra: serde_json::Value| {
            let engine = self
                .lock()
                .get(id)
                .ok()
                .and_then(|s| s.info.engine.clone())
                .unwrap_or_default();
            let mut p = json!({"cwd": cwd, "mcpServers": acp::mcp_servers_json(&mcp, &engine)});
            if let Some(o) = extra.as_object() {
                for (k, v) in o {
                    p[k] = v.clone();
                }
            }
            p
        };
        let loaded = match previous.filter(|_| can_load) {
            Some(prev) => conn
                .request(
                    "session/load",
                    params(json!({"sessionId": prev})),
                    Duration::from_secs(120),
                )
                .ok()
                .map(|_| prev),
            None => None,
        };
        let (session, fresh) = match loaded {
            Some(s) => (s, false),
            None => {
                let r = conn.request("session/new", params(json!({})), Duration::from_secs(120))?;
                let s = r["sessionId"]
                    .as_str()
                    .context("the agent gave no session id")?
                    .to_string();
                (s, true)
            }
        };
        let mut inner = self.lock();
        let s = inner.get(id)?;
        if s.generation != generation {
            return Ok(());
        }
        s.info.engine_session = Some(session.clone());
        if let Some(Proc::Acp {
            session: slot,
            intro,
            ..
        }) = &mut s.proc
        {
            *slot = Some(session);
            if fresh {
                *intro = note;
            }
        }
        self.save(&inner);
        Ok(())
    }

    /// Something an ACP agent sent: chat updates, permission questions, file
    /// access through Commonshell, or its exit.
    fn on_acp(
        &self,
        id: &str,
        generation: u64,
        label: &str,
        conn: &Arc<acp::Conn>,
        msg: acp::Incoming,
    ) {
        match msg {
            acp::Incoming::Notification { method, params } if method == "session/update" => {
                let mut inner = self.lock();
                let Ok(s) = inner.get(id) else { return };
                if s.generation != generation {
                    return;
                }
                let mut already_shown = false;
                if let Some(call) = acp::call_id(&params) {
                    let shown = s.log.iter().rposition(
                        |i| matches!(i, ChatItem::ToolUse { id, .. } if id == call),
                    );
                    already_shown = shown.is_some();
                    match shown {
                        Some(seq) => {
                            if acp::fill_call(&mut s.log[seq], &params) {
                                let item = s.log[seq].clone();
                                (self.sink)(SessionEvent::ChatUpdate { id: id.into(), seq, item });
                            }
                        }
                        None => {
                            if let Some(item) = acp::first_update(&params) {
                                push_item(&self.sink, s, item);
                            }
                        }
                    }
                }
                for change in acp::update_items(&params) {
                    if already_shown
                        && matches!(change, acp::Change::Push(ChatItem::ToolUse { .. }))
                    {
                        continue;
                    }
                    apply_change(&self.sink, s, change);
                }
            }
            acp::Incoming::Notification { .. } => {}
            acp::Incoming::Request {
                id: rid,
                method,
                params,
            } => match method.as_str() {
                "session/request_permission" => {
                    let mut inner = self.lock();
                    let Ok(s) = inner.get(id) else { return };
                    if s.generation != generation {
                        let _ = conn.respond(&rid, acp::permission_outcome(None, &[]));
                        return;
                    }
                    let call = params["toolCall"]["toolCallId"].as_str();
                    let known = s.log.iter().rev().find_map(|i| match i {
                        ChatItem::ToolUse { id, input, .. } if Some(id.as_str()) == call => {
                            Some(input)
                        }
                        _ => None,
                    });
                    let item = acp::permission_item(&rid, &params, known);
                    if let Some(answer) = self.grade_item(s, &item) {
                        let options = params["options"].as_array().cloned().unwrap_or_default();
                        let _ =
                            conn.respond(&rid, acp::permission_outcome(Some(answer.0), &options));
                        push_answered(&self.sink, s, item, answer);
                        return;
                    }
                    push_item(&self.sink, s, item);
                    s.info.status = Status::Waiting;
                    s.bump();
                    drop(inner);
                    self.emit_status(id);
                }
                "fs/read_text_file" => {
                    let _ = match acp::read_text_file(&params) {
                        Ok(v) => conn.respond(&rid, v),
                        Err(e) => conn.respond_error(&rid, -32603, &format!("{e:#}")),
                    };
                }
                "fs/write_text_file" => {
                    // Writes go through Commonshell: protected paths never, and in
                    // Autonomous mode nothing outside the project either.
                    let (cwd, autonomous) = {
                        let mut inner = self.lock();
                        let auto = inner.settings.permissions == grade::Mode::Autonomous;
                        (
                            inner
                                .get(id)
                                .map(|s| PathBuf::from(&s.info.cwd))
                                .unwrap_or_default(),
                            auto,
                        )
                    };
                    let target = params["path"].as_str().unwrap_or_default();
                    let home = std::env::home_dir().unwrap_or_default();
                    let refused = match grade::classify(
                        &grade::Action::Edit(PathBuf::from(target)),
                        &cwd,
                        &home,
                    ) {
                        Err(why) => Some(why),
                        Ok((g, _, why)) if autonomous && g >= grade::Grade::G4 => Some(why),
                        Ok(_) => None,
                    };
                    if let Some(why) = refused {
                        let _ =
                            conn.respond_error(&rid, -32603, &format!("Commonshell refused: {why}"));
                        return;
                    }
                    let _ = match acp::write_text_file(&params) {
                        Ok(_) => {
                            (self.sink)(SessionEvent::Files { id: id.into() });
                            conn.respond(&rid, json!({}))
                        }
                        Err(e) => conn.respond_error(&rid, -32603, &format!("{e:#}")),
                    };
                }
                _ => {
                    let _ = conn.respond_error(&rid, -32601, &format!("{method} is not supported"));
                }
            },
            acp::Incoming::Closed { code, stderr } => {
                let mut inner = self.lock();
                let Ok(s) = inner.get(id) else { return };
                if s.generation != generation || s.proc.is_none() {
                    return;
                }
                s.proc = None;
                s.info.status = Status::Exited;
                s.bump();
                let mut text = match code {
                    Some(c) => format!("{label} exited with code {c}."),
                    None => format!("{label} exited."),
                };
                if !stderr.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(&stderr);
                }
                push_item(&self.sink, s, ChatItem::Notice { text });
                drop(inner);
                self.emit_status(id);
            }
        }
    }

    /// A prompt turn ended (`session/prompt` answered).
    fn acp_turn_done(
        &self,
        id: &str,
        generation: u64,
        reply: std::result::Result<serde_json::Value, String>,
    ) {
        let mut inner = self.lock();
        let Ok(s) = inner.get(id) else { return };
        if s.generation != generation {
            return;
        }
        let (is_error, result) = match &reply {
            Ok(v) => match v["stopReason"].as_str() {
                Some("end_turn") | None => (false, None),
                Some("cancelled") => (false, Some("Stopped.".to_string())),
                Some(other) => (true, Some(format!("Stopped: {}", other.replace('_', " ")))),
            },
            Err(e) => (true, Some(e.clone())),
        };
        note_lessons(&self.sink, s);
        let usage = reply
            .as_ref()
            .ok()
            .map(|v| v["usage"].clone())
            .unwrap_or_default();
        push_item(
            &self.sink,
            s,
            ChatItem::Done {
                is_error,
                result,
                input_tokens: usage["inputTokens"].as_u64(),
                output_tokens: usage["outputTokens"].as_u64(),
                duration_ms: None,
                denied: Vec::new(),
            },
        );
        if matches!(s.info.status, Status::Busy | Status::Waiting) {
            s.info.status = Status::Ready;
            s.bump();
        }
        drop(inner);
        self.emit_status(id);
    }

    fn emit_status(&self, id: &str) {
        if let Some(info) = self.info(id) {
            (self.sink)(SessionEvent::Status {
                id: info.id,
                status: info.status,
                mode: info.mode,
                rev: info.rev,
            });
        }
    }
}

/// Shell tabs: notice Claude Code, Kiro or Antigravity started (or quit) in them by hand,
/// and find the conversation each one writes (see [`cli`]). One `ps` call
/// covers every shell; the file lookups happen outside the lock.
fn watch_cli(inner: &Mutex<Inner>, events: &mut Vec<SessionEvent>) {
    let lock = || inner.lock().unwrap_or_else(|e| e.into_inner());
    // Each shell's foreground process, its folder, and the agent seen there last time.
    let (shells, gone): (Vec<(String, i32, String, Option<i32>)>, Vec<String>) = {
        let inner = lock();
        #[cfg(windows)]
        let procs = inner
            .sessions
            .iter()
            .any(|s| s.info.shell)
            .then(cli::win::processes)
            .unwrap_or_default();
        let mut shells = Vec::new();
        let mut gone = Vec::new();
        for s in inner.sessions.iter().filter(|s| s.info.shell) {
            let leader = match &s.proc {
                #[cfg(unix)]
                Some(Proc::Pty { master, .. }) => master.process_group_leader(),
                // Windows consoles have no foreground process group: look
                // for an agent among the shell's children.
                #[cfg(windows)]
                Some(Proc::Pty { pid: Some(shell), .. }) => cli::win::agent_child(&procs, *shell).map(|p| p as i32),
                _ => None,
            };
            match leader {
                Some(pid) => shells.push((s.info.id.clone(), pid, s.info.cwd.clone(), s.cli.as_ref().map(|c| c.pid))),
                None if s.cli.is_some() => gone.push(s.info.id.clone()),
                None => {}
            }
        }
        (shells, gone)
    };
    let mut changes: Vec<(String, Option<(cli::Engine, Option<String>, CliRun)>)> =
        gone.into_iter().map(|id| (id, None)).collect();
    if !shells.is_empty() {
        let procs = cli::ps(&shells.iter().map(|(_, pid, _, _)| *pid).collect::<Vec<_>>());
        // `ps` failed: change nothing rather than lose every agent.
        if !procs.is_empty() {
            for (id, pid, cwd, known) in shells {
                let agent = procs.get(&pid).and_then(|p| {
                    let args: Vec<&str> = p.args.iter().map(String::as_str).collect();
                    cli::classify(&args).map(|(engine, session)| (engine, session, p.started))
                });
                match agent {
                    Some(_) if known == Some(pid) => {}
                    Some((engine, session, started)) => {
                        let cwd = cli::proc_cwd(pid).unwrap_or_else(|| PathBuf::from(cwd));
                        changes.push((id, Some((engine, session, CliRun { pid, started, cwd }))));
                    }
                    None if known.is_some() => changes.push((id, None)),
                    None => {}
                }
            }
        }
    }
    // Conversations still to find, and the ones other tabs have.
    let (pending, taken): (Vec<(String, i32, cli::Engine, CliRun)>, Vec<String>) = {
        let mut inner = lock();
        let mut changed = false;
        for (id, agent) in changes {
            let Ok(s) = inner.get(&id) else { continue };
            match agent {
                Some((engine, session, run)) => {
                    s.cli = Some(run);
                    s.info.cli_agent = Some(cli::CliAgent { engine, session });
                }
                None => {
                    s.cli = None;
                    s.info.cli_agent = None;
                }
            }
            changed = true;
            events.push(SessionEvent::ChatReset { id });
        }
        if changed {
            events.push(SessionEvent::SessionsChanged);
        }
        let mut taken = Vec::new();
        for s in &inner.sessions {
            taken.push(s.info.id.clone());
            taken.extend(s.info.engine_session.clone());
            taken.extend(s.info.cli_agent.as_ref().and_then(|a| a.session.clone()));
        }
        let pending = inner
            .sessions
            .iter()
            .filter_map(|s| {
                let a = s.info.cli_agent.as_ref().filter(|a| a.session.is_none())?;
                let run = s.cli.clone()?;
                Some((s.info.id.clone(), run.pid, a.engine, run))
            })
            .collect();
        (pending, taken)
    };
    for (id, pid, engine, run) in pending {
        let found = match engine {
            cli::Engine::Claude => chat::projects_dir().and_then(|p| cli::find_claude(&p, &run.cwd, run.started, &taken)),
            cli::Engine::Kiro => cli::kiro_root().and_then(|r| cli::find_kiro(&r, &run.cwd, run.started, &taken)),
            cli::Engine::Antigravity => cli::find_antigravity(run.pid, run.started, &taken),
        };
        let Some(found) = found else { continue };
        let mut inner = lock();
        let Ok(s) = inner.get(&id) else { continue };
        if s.cli.as_ref().is_some_and(|c| c.pid == pid)
            && let Some(a) = s.info.cli_agent.as_mut()
        {
            a.session = Some(found);
            events.push(SessionEvent::ChatReset { id });
        }
    }
}

/// Whether a terminal tab's agent is working, by its screen: Claude Code shows
/// "esc to interrupt", Antigravity starts its last line with "esc to cancel".
fn shows_work(info: &SessionInfo, screen: &str) -> bool {
    let agy = info.engine.as_deref() == Some("antigravity")
        || info.cli_agent.as_ref().is_some_and(|a| a.engine == cli::Engine::Antigravity);
    if agy {
        return screen.lines().rev().find(|l| !l.trim().is_empty()).is_some_and(|l| l.trim_start().starts_with("esc to cancel"));
    }
    screen.contains("esc to interrupt")
}

/// Where a tab's conversation is saved, for reading it as chat when the tab
/// has no chat-mode log of its own (see [`Manager::chat_log`]).
fn convo_of(info: &SessionInfo) -> Option<cli::Convo> {
    if info.custom_command.is_some() {
        return None;
    }
    if info.shell {
        let agent = info.cli_agent.as_ref()?;
        let id = agent.session.clone()?;
        return Some(match agent.engine {
            cli::Engine::Claude => cli::Convo::Claude(id),
            cli::Engine::Kiro => cli::Convo::Kiro(id),
            cli::Engine::Antigravity => cli::Convo::Antigravity(id),
        });
    }
    match info.engine.as_deref() {
        Some("kiro") => info.engine_session.clone().map(cli::Convo::Kiro),
        Some("antigravity") => info.engine_session.clone().map(cli::Convo::Antigravity),
        // Claude Code's session id is the tab's.
        _ => Some(cli::Convo::Claude(info.id.clone())),
    }
}

/// What the app may count about sessions (the desktop turns these into its opt-in
/// usage counts, see `on_usage`). Only the kind of agent, never a name, path or prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usage {
    /// A new session (tab) was opened, here or from a phone. Restarts, mode switches,
    /// restored and reopened tabs are not new. `memory`: a Commonshell agent session.
    Started { agent: &'static str, memory: bool },
    /// An earlier session was picked up again: a restored tab started, or a closed one reopened.
    Resumed { agent: &'static str },
    /// A new session's agent could not be launched (also counted as `Started`).
    StartFailed { agent: &'static str },
}

/// Engines the counts name; any other (one added in settings) is `other`.
const COUNTED_ENGINES: &[&str] = &[engines::CLAUDE, "antigravity", "opencode", "kiro", "codex", "grok"];

/// The agent a session runs, as a fixed label: an engine from `COUNTED_ENGINES`,
/// `shell`, `command`, or `other`. Never the caller's text.
fn agent_label(info: &SessionInfo) -> &'static str {
    if info.shell {
        "shell"
    } else if info.custom_command.is_some() {
        "command"
    } else {
        let engine = info.engine.as_deref().unwrap_or(engines::CLAUDE);
        COUNTED_ENGINES.iter().copied().find(|e| *e == engine).unwrap_or("other")
    }
}

static USAGE: std::sync::OnceLock<fn(Usage)> = std::sync::OnceLock::new();

/// Where session counts go (the app sets this once, at launch). Without it nothing is counted.
pub fn on_usage(sink: fn(Usage)) {
    let _ = USAGE.set(sink);
}

#[cfg(test)]
thread_local! {
    /// What this test thread counted, in place of the app's sink.
    static COUNTED: std::cell::RefCell<Vec<Usage>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn count(usage: Usage) {
    #[cfg(test)]
    COUNTED.with(|c| c.borrow_mut().push(usage));
    #[cfg(not(test))]
    if let Some(sink) = USAGE.get() {
        sink(usage);
    }
}

/// A number for each run of an agent, never used twice. Counting per session
/// isn't enough: closing and reopening a tab makes a new `Session` under the same
/// id, and the closed run's exit, arriving late, would match the new run's number.
fn next_run() -> u64 {
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn new_session(info: SessionInfo) -> Session {
    Session {
        info,
        naming: false,
        proc: None,
        generation: next_run(),
        log: Vec::new(),
        scrollback: VecDeque::new(),
        pty_total: 0,
        screen: Screen::new(30, 100),
        lessons: Vec::new(),
        cli: None,
        home_ok: false,
        limit: None,
        limit_resets_at: None,
        size: PtySize {
            rows: 30,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        },
    }
}

fn push_pty(sink: &Sink, s: &mut Session, bytes: &[u8]) {
    let offset = s.pty_total;
    s.pty_total += bytes.len() as u64;
    s.scrollback.extend(bytes);
    s.screen.feed(bytes);
    if s.scrollback.len() > SCROLLBACK {
        let excess = s.scrollback.len() - SCROLLBACK;
        s.scrollback.drain(..excess);
    }
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    sink(SessionEvent::Pty {
        id: s.info.id.clone(),
        offset,
        data,
    });
}

fn push_item(sink: &Sink, s: &mut Session, item: ChatItem) {
    s.log.push(item.clone());
    sink(SessionEvent::Chat {
        id: s.info.id.clone(),
        seq: s.log.len() - 1,
        item,
    });
}

/// Stop a process: terminal processes get a hangup; chat processes get EOF
/// and a moment to exit before being killed.
/// A permission question answered without asking: shown answered, with the reason.
fn push_answered(sink: &Sink, s: &mut Session, mut item: ChatItem, answer: (Decision, String)) {
    if let ChatItem::Permission { decision, .. } = &mut item {
        *decision = Some(answer.0);
    }
    push_item(sink, s, item);
    push_item(sink, s, ChatItem::Notice { text: answer.1 });
}

/// At the end of a turn: what it taught, shown now and offered to the agent
/// with the next message.
/// The Claude sessions Commonshell started, one id per line: what its token
/// savings are measured over (closed tabs drop out of `sessions.json`).
const CLAUDE_TABS: &str = "claude-tabs.txt";

fn note_claude_tab(dir: &Path, id: &str) {
    let path = dir.join(CLAUDE_TABS);
    let known = fs::read_to_string(&path).unwrap_or_default();
    if known.lines().any(|l| l == id) {
        return;
    }
    let line = format!("{id}\n");
    if let Err(e) = fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.write_all(line.as_bytes())) {
        eprintln!("could not note session {id}: {e}");
    }
}

/// Every Claude session id Commonshell started from `state_dir`: those it noted,
/// plus the open and recently closed tabs (from before it noted them).
pub fn claude_tab_ids(state_dir: &Path) -> std::collections::HashSet<String> {
    let mut ids: std::collections::HashSet<String> = fs::read_to_string(state_dir.join(CLAUDE_TABS))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    let saved: serde_json::Value = fs::read_to_string(state_dir.join("sessions.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for list in ["sessions", "recent"] {
        for s in saved[list].as_array().into_iter().flatten() {
            if s["shell"] != true && s["engine"].is_null() && s["custom_command"].is_null()
                && let Some(id) = s["id"].as_str()
            {
                ids.insert(id.to_string());
            }
        }
    }
    ids
}

fn note_lessons(sink: &Sink, s: &mut Session) {
    let found = observe::lessons(observe::last_turn(&s.log));
    if found.is_empty() {
        return;
    }
    let text = format!("Commonshell noticed: {}", found.join("; "));
    s.lessons = found;
    push_item(sink, s, ChatItem::Notice { text });
}

/// Apply one ACP update: stream chunks extend the reply (or replayed user
/// message) being built; anything else is a new item.
fn apply_change(sink: &Sink, s: &mut Session, change: acp::Change) {
    let seq = s.log.len().wrapping_sub(1);
    match (change, s.log.last_mut()) {
        (acp::Change::AppendText(more), Some(ChatItem::Text { text }))
            if !text.starts_with("Plan:\n") =>
        {
            text.push_str(&more);
            let item = s.log[seq].clone();
            sink(SessionEvent::ChatUpdate {
                id: s.info.id.clone(),
                seq,
                item,
            });
        }
        (acp::Change::AppendUser(more), Some(ChatItem::User { text })) => {
            text.push_str(&more);
            let item = s.log[seq].clone();
            sink(SessionEvent::ChatUpdate {
                id: s.info.id.clone(),
                seq,
                item,
            });
        }
        (acp::Change::AppendText(text), _) => push_item(sink, s, ChatItem::Text { text }),
        (acp::Change::AppendUser(text), _) => push_item(sink, s, ChatItem::User { text }),
        (acp::Change::Push(item), _) => push_item(sink, s, item),
    }
}

fn stop(proc: Option<Proc>) {
    match proc {
        None => {}
        Some(Proc::Pty {
            mut killer,
            master,
            writer,
            ..
        }) => {
            let _ = killer.kill();
            drop(writer);
            drop(master);
        }
        Some(Proc::Chat { stdin, child }) => {
            drop(stdin);
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            for _ in 0..10 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        Some(Proc::Acp { conn, .. }) => conn.kill(),
    }
}

/// Read saved state. A damaged file (a crash mid-write on an older version,
/// a bad edit) is kept aside and the last good copy is used, so tabs and
/// settings are never silently reset.
fn load_state(path: &Path) -> SavedState {
    let backup = path.with_extension("json.bak");
    let parse =
        |p: &Path| -> Option<SavedState> { serde_json::from_slice(&fs::read(p).ok()?).ok() };
    if let Some(s) = parse(path) {
        return s;
    }
    if path.exists() {
        let aside = path.with_extension(format!("json.damaged-{}", now_secs()));
        let _ = fs::copy(path, &aside);
        eprintln!(
            "sessions file was damaged; kept it as {} and used the backup",
            aside.display()
        );
    }
    parse(&backup).unwrap_or_default()
}

/// Write state so that a crash at any moment leaves a readable file: write a
/// temporary file, flush it to disk, keep the previous file as a backup, then
/// swap the new one in.
fn save_state(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if path.exists() {
        let _ = fs::copy(path, path.with_extension("json.bak"));
    }
    fs::rename(&tmp, path)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn expand_home(path: &str) -> String {
    match (path.strip_prefix('~'), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{home}{rest}")
        }
        _ => path.to_string(),
    }
}

fn folder_name(cwd: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() && cwd.trim_end_matches('/') == home.trim_end_matches('/') {
        return "~".into();
    }
    PathBuf::from(cwd)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| cwd.to_string())
}

/// Tests start agents in temporary folders: trust them all.
#[cfg(test)]
fn trusting(m: Manager) -> Manager {
    m.trust_folder("/").unwrap();
    m
}

#[cfg(test)]
mod acp_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_each_kind_of_tab_keeps_its_conversation() {
        let info = |shell: bool, engine: Option<&str>, engine_session: Option<&str>| SessionInfo {
            id: "tab1".into(),
            title: String::new(),
            title_source: TitleSource::Folder,
            cwd: "/p".into(),
            mode: Mode::Terminal,
            status: Status::Ready,
            agent: false,
            shell,
            engine: engine.map(str::to_string),
            engine_session: engine_session.map(str::to_string),
            prompt: None,
            worktree: None,
            cli_agent: None,
            claude_agent: None,
            custom_command: None,
            gated: false,
            rev: 0,
        };
        use cli::Convo;
        assert_eq!(convo_of(&info(false, None, None)), Some(Convo::Claude("tab1".into())));
        // A Kiro terminal tab reads Kiro's own saved chat, once its id is known.
        assert_eq!(convo_of(&info(false, Some("kiro"), Some("sess_1"))), Some(Convo::Kiro("sess_1".into())));
        assert_eq!(convo_of(&info(false, Some("kiro"), None)), None);
        // So does an Antigravity one.
        assert_eq!(convo_of(&info(false, Some("antigravity"), Some("a1"))), Some(Convo::Antigravity("a1".into())));
        assert_eq!(convo_of(&info(false, Some("antigravity"), None)), None);
        // A shell has one only while an agent started in it has one.
        let mut shell = info(true, None, None);
        assert_eq!(convo_of(&shell), None);
        shell.cli_agent = Some(cli::CliAgent { engine: cli::Engine::Kiro, session: None });
        assert_eq!(convo_of(&shell), None);
        shell.cli_agent = Some(cli::CliAgent { engine: cli::Engine::Kiro, session: Some("sess_2".into()) });
        assert_eq!(convo_of(&shell), Some(Convo::Kiro("sess_2".into())));
        shell.cli_agent = Some(cli::CliAgent { engine: cli::Engine::Claude, session: Some("c1".into()) });
        assert_eq!(convo_of(&shell), Some(Convo::Claude("c1".into())));
        shell.cli_agent = Some(cli::CliAgent { engine: cli::Engine::Antigravity, session: Some("a1".into()) });
        assert_eq!(convo_of(&shell), Some(Convo::Antigravity("a1".into())));
    }

    fn manager(dir: &std::path::Path) -> (Manager, Arc<Mutex<Vec<SessionEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let e = events.clone();
        let sink: Sink = Arc::new(move |ev| e.lock().unwrap().push(ev));
        (trusting(Manager::open(dir.to_path_buf(), sink).unwrap()), events)
    }

    /// A stand-in `claude`: echoes its args, then acts per mode.
    fn fake_claude(dir: &std::path::Path) -> String {
        let path = dir.join("claude");
        fs::write(
            &path,
            r#"#!/bin/sh
case "$*" in
  *--no-session-persistence*) sleep 0.3; echo "Cart review"; exit 0 ;;
esac
case "$1" in
  -p)
    while IFS= read -r line; do
      echo '{"type":"system","subtype":"init"}'
      case "$line" in
        *needs-permission*)
          echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"/x"},"description":"x","permission_suggestions":[],"tool_use_id":"t1"}}'
          IFS= read -r answer
          case "$answer" in *'"behavior":"deny"'*) verdict=denied ;; *) verdict=allowed ;; esac
          echo "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"write $verdict\"}]}}" ;;
        *)
          echo '{"type":"assistant","message":{"content":[{"type":"text","text":"hello back"}]}}' ;;
      esac
      echo '{"type":"result","is_error":false,"result":"ok","permission_denials":[]}'
    done ;;
  *)
    echo "TERMINAL $* child=${CLAUDE_CODE_CHILD_SESSION:-none}"
    read -r line
    echo "GOT $line" ;;
esac
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    fn wait_for(mut check: impl FnMut() -> bool) {
        for _ in 0..100 {
            if check() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out");
    }

    fn pty_text(m: &Manager, id: &str) -> String {
        let snap = m.pty_snapshot(id).unwrap();
        String::from_utf8_lossy(
            &base64::engine::general_purpose::STANDARD
                .decode(snap.data)
                .unwrap(),
        )
        .into_owned()
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn terminal_session_runs_and_takes_input() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            claude_path: Some(claude),
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!(s.mode, Mode::Terminal);
        wait_for(|| pty_text(&m, &s.id).contains("TERMINAL --session-id"));
        // Set by `parent_session_markers_are_not_inherited` in this process too;
        // either way a child must never see it.
        assert!(!pty_text(&m, &s.id).contains("child=1"));
        m.write(&s.id, b"ping\r").unwrap();
        wait_for(|| pty_text(&m, &s.id).contains("GOT ping"));
        wait_for(|| m.list()[0].status == Status::Exited);
    }

    /// The closed run's exit is handled 50 ms after its process ends, so a tab
    /// reopened at once is already running by then. It must stay running.
    #[cfg(unix)]
    #[test]
    fn a_tab_reopened_at_once_is_not_ended_by_its_old_process() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let claude = dir.path().join("idle-claude");
        std::fs::write(&claude, "#!/bin/sh\nwhile read -r line; do :; done\n").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude.to_string_lossy().into()),
            ..Settings::default()
        })
        .unwrap();
        let id = m.create(Some(dir.path().to_string_lossy().into())).unwrap().id;
        for _ in 0..3 {
            m.close(&id).unwrap();
            m.reopen(&id).unwrap();
            std::thread::sleep(Duration::from_millis(400));
            assert_ne!(m.list()[0].status, Status::Exited);
            assert!(m.lock().get(&id).unwrap().proc.is_some());
        }
        m.shutdown();
    }

    #[test]
    fn workers_start_only_behind_the_gate_and_stay_behind_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let (claude, seen) = (dir.path().join("worker-claude"), dir.path().join("seen"));
        std::fs::write(
            &claude,
            format!("#!/bin/sh\necho \"$CS_GATE_ROOT|$*\" >> '{}'\nwhile read -r line; do :; done\n", seen.display()),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        m.set_settings(Settings {
            claude_path: Some(claude.to_string_lossy().into()),
            permission_mode: Some("default".into()),
            ..Settings::default()
        })
        .unwrap();
        let cwd = dir.path().to_string_lossy().into_owned();
        assert!(m.create_worker(&cwd, "Billing").is_err(), "no gate, no worker");
        assert!(m.list().is_empty());

        m.set_worker_args(Some(vec!["--settings".into(), "/gate.json".into()]));
        let w = m.create_worker(&cwd, "Billing").unwrap();
        assert!(w.gated && w.mode == Mode::Chat && w.title == "Billing");
        let read = || std::fs::read_to_string(&seen).unwrap_or_default();
        wait_for(|| read().contains("--settings /gate.json"));
        assert!(read().contains("--dangerously-skip-permissions"));
        assert!(read().starts_with(&format!("{cwd}|")), "{}", read());

        // Closed and reopened, it is still a worker, and still needs the gate.
        m.close(&w.id).unwrap();
        assert!(m.reopen(&w.id).unwrap().gated);
        m.set_worker_args(None);
        assert!(m.restart(&w.id).is_err());
        // And it is after the app restarts.
        let saved = std::fs::read_to_string(m.state_file.as_path()).unwrap();
        assert!(saved.contains("\"gated\": true") || saved.contains("\"gated\":true"));
        m.shutdown();
    }

    #[test]
    fn agent_sessions_get_memory_wiring_and_report_closing() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        m.set_settings(Settings {
            claude_path: Some(fake_claude(dir.path())),
            ..Settings::default()
        })
        .unwrap();
        let closed = Arc::new(Mutex::new(Vec::<String>::new()));
        let c = closed.clone();
        m.set_agent(Some(AgentSetup {
            args: vec!["--mcp-config".into(), "/m.json".into()],
            note: "MEMORY RULE".into(),
            mcp: Vec::new(),
            recall: None,
            on_close: Some(Arc::new(move |id, _cwd| {
                c.lock().unwrap().push(id.to_string())
            })),
        }));
        let cwd = Some(dir.path().to_string_lossy().into_owned());
        // A plain new tab has memory too; a shell tab does not.
        let plain = m.create(cwd.clone()).unwrap();
        let agent = m.create_agent(cwd.clone()).unwrap();
        let shell = m.create_shell(cwd).unwrap();
        assert!(agent.agent && plain.agent && !shell.agent);
        wait_for(|| pty_text(&m, &agent.id).contains("--mcp-config /m.json"));
        assert!(pty_text(&m, &agent.id).contains("MEMORY RULE"));
        wait_for(|| pty_text(&m, &plain.id).contains("--mcp-config /m.json"));

        m.close(&shell.id).unwrap();
        m.close(&plain.id).unwrap();
        m.close(&agent.id).unwrap();
        assert_eq!(*closed.lock().unwrap(), vec![plain.id.clone(), agent.id.clone()]);
        // Reopened agent sessions are still agent sessions.
        assert!(m.reopen(&agent.id).unwrap().agent);
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn parent_session_markers_are_not_inherited() {
        // SAFETY: tests in this module don't read this variable concurrently
        // except through children, which is what is being checked.
        unsafe { std::env::set_var("CLAUDE_CODE_CHILD_SESSION", "1") };
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            claude_path: Some(claude),
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        wait_for(|| pty_text(&m, &s.id).contains("TERMINAL"));
        assert!(
            pty_text(&m, &s.id).contains("child=none"),
            "{}",
            pty_text(&m, &s.id)
        );
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn asks_before_starting_an_agent_in_the_home_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = std::env::home_dir().unwrap().to_string_lossy().to_string();
        let m = Manager::open(dir.path().into(), Arc::new(|_| {})).unwrap();
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(fake_claude(dir.path())),
            ..Settings::default()
        })
        .unwrap();
        m.trust_folder(&home).unwrap();
        let s = m.create(Some(home.clone())).unwrap();
        assert_eq!(s.status, Status::Waiting, "nothing runs in home before the answer");
        assert_eq!(s.prompt.unwrap().question, trust::HOME_QUESTION);
        assert!(m.answer(&s.id, trust::HOME_FOLDER).is_err(), "handled by the app");

        m.answer(&s.id, trust::HOME_ONCE).unwrap();
        let info = m.list().into_iter().find(|i| i.id == s.id).unwrap();
        assert_eq!((info.status, info.prompt), (Status::Ready, None));
        m.restart(&s.id).unwrap();
        assert_eq!(m.list()[0].prompt, None, "once is for this tab until the app restarts");
        assert!(!m.settings().allow_home);

        let s2 = m.create(Some(home.clone())).unwrap();
        assert!(s2.prompt.is_some(), "asked again for another tab");
        m.answer(&s2.id, trust::HOME_ALWAYS).unwrap();
        assert!(m.settings().allow_home);
        let s3 = m.create(Some(home)).unwrap();
        assert_eq!((s3.status, s3.prompt), (Status::Ready, None));

        // Folders inside home and shells are never asked about.
        m.set_settings(Settings { allow_home: false, ..m.settings() }).unwrap();
        let inner = tempfile::tempdir_in(std::env::home_dir().unwrap()).unwrap();
        let s4 = m.create(Some(inner.path().to_string_lossy().into())).unwrap();
        assert_ne!(s4.prompt.map(|p| p.question), Some(trust::HOME_QUESTION.into()));
        let sh = m.create_shell(Some(std::env::home_dir().unwrap().to_string_lossy().into())).unwrap();
        assert_eq!(sh.prompt, None);
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn chat_mode_asks_before_starting_in_an_untrusted_folder() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let m = Manager::open(dir.path().into(), Arc::new(|_| {})).unwrap();
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(fake_claude(dir.path())),
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(work.path().to_string_lossy().into())).unwrap();
        assert_eq!(s.status, Status::Waiting, "not started before the answer");
        let prompt = s.prompt.expect("the trust question");
        assert_eq!(prompt.question, trust::QUESTION);
        assert!(m.send(&s.id, "hello").is_err());

        m.answer(&s.id, trust::NO).unwrap();
        let info = m.list().into_iter().find(|i| i.id == s.id).unwrap();
        assert_eq!((info.status, info.prompt), (Status::Exited, None));
        assert!(matches!(m.chat_log(&s.id).unwrap().last(), Some(ChatItem::Notice { .. })));

        m.restart(&s.id).unwrap();
        assert!(m.list()[0].prompt.is_some(), "asked again");
        m.answer(&s.id, trust::YES).unwrap();
        assert_eq!(m.list()[0].status, Status::Ready);
        m.send(&s.id, "hello").unwrap();
        wait_for(|| m.chat_log(&s.id).unwrap().iter().any(|i| matches!(i, ChatItem::Done { .. })));

        // Remembered, and for folders inside it too.
        let inner = work.path().join("inner");
        fs::create_dir(&inner).unwrap();
        let again = Manager::open(dir.path().into(), Arc::new(|_| {})).unwrap();
        let s2 = again.create(Some(inner.to_string_lossy().into())).unwrap();
        assert_eq!((s2.status, s2.prompt), (Status::Ready, None));
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn chat_session_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let (m, events) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!((s.mode, s.status), (Mode::Chat, Status::Ready));
        m.send(&s.id, "hello").unwrap();
        wait_for(|| m.chat_log(&s.id).unwrap().len() == 3);
        let log = m.chat_log(&s.id).unwrap();
        assert_eq!(
            log[0],
            ChatItem::User {
                text: "hello".into()
            }
        );
        assert_eq!(
            log[1],
            ChatItem::Text {
                text: "hello back".into()
            }
        );
        assert!(matches!(
            log[2],
            ChatItem::Done {
                is_error: false,
                ..
            }
        ));
        wait_for(|| m.list()[0].status == Status::Ready);
        let seqs: Vec<usize> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Chat { seq, .. } => Some(*seq),
                _ => None,
            })
            .collect();
        assert_eq!(seqs, [0, 1, 2]);
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn agent_tasks_are_chats_in_terminal_mode() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let mut settings = Settings {
            mode: Mode::Terminal,
            claude_path: Some(fake_claude(dir.path())),
            ..Settings::default()
        };
        m.set_settings(settings.clone()).unwrap();
        let work = m.agent_tasks_dir().join("work").join("t1");
        std::fs::create_dir_all(&work).unwrap();
        let task = m.create(Some(work.to_string_lossy().into())).unwrap();
        let own = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!((task.mode, own.mode), (Mode::Chat, Mode::Terminal));

        // Switching the mode restarts the person's tabs, not the task.
        let generation = |id: &str| m.lock().get(id).unwrap().generation;
        let before = (generation(&task.id), generation(&own.id));
        settings.mode = Mode::Chat;
        m.set_settings(settings.clone()).unwrap();
        settings.mode = Mode::Terminal;
        m.set_settings(settings).unwrap();
        assert_eq!(generation(&task.id), before.0);
        assert!(generation(&own.id) > before.1);

        // Closed and reopened, and restored after a restart.
        m.close(&task.id).unwrap();
        assert_eq!(m.reopen(&task.id).unwrap().mode, Mode::Chat);
        let again = Manager::open(m.state_file.parent().unwrap().into(), Arc::new(|_| {})).unwrap();
        let mode = |id: &str| again.list().into_iter().find(|s| s.id == id).unwrap().mode;
        assert_eq!((mode(&task.id), mode(&own.id)), (Mode::Chat, Mode::Terminal));
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn mode_switch_restarts_running_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let claude = fake_claude(dir.path());
        let mut settings = Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            ..Settings::default()
        };
        m.set_settings(settings.clone()).unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        settings.mode = Mode::Terminal;
        m.set_settings(settings).unwrap();
        let info = &m.list()[0];
        assert_eq!(info.mode, Mode::Terminal);
        wait_for(|| pty_text(&m, &s.id).contains("TERMINAL"));
        // A message (from a phone) is typed into the terminal and sent.
        m.send(&s.id, "from my phone").unwrap();
        wait_for(|| {
            let t = pty_text(&m, &s.id);
            t.contains("GOT") && t.contains("from my phone")
        });
    }

    #[test]
    fn the_files_panel_lists_only_what_the_session_touched_or_the_person_made() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/other.rs"), "fn other() {} // needle").unwrap();
        let (m, _) = manager(dir.path());
        let s = m
            .create_shell(Some(work.to_string_lossy().into()))
            .unwrap();
        let call = |name: &str, args: serde_json::Value| {
            let mut args = args;
            args["id"] = json!(s.id);
            api::dispatch(&m, name, &args).unwrap()
        };
        // A shell has no conversation: nothing, never the folder.
        assert_eq!(call("files", json!({}))["files"], json!([]));
        assert_eq!(call("file_search", json!({"query": "needle", "contents": true}))["hits"], json!([]));
        // What the person makes or uploads here is the session's.
        let made = call("file_create", json!({"path": "notes/todo.md"}))["path"].as_str().unwrap().to_string();
        call("file_upload", json!({"path": "up.txt", "data": "bmVlZGxlIGhlcmU=", "on_conflict": "ask"}));
        let files = call("files", json!({}));
        let names: Vec<&str> = files["files"].as_array().unwrap().iter().map(|f| f["display"].as_str().unwrap()).collect();
        assert_eq!(names, ["up.txt", "notes/todo.md"]);
        let found = call("file_search", json!({"query": "needle", "contents": true}));
        let hits: Vec<&str> = found["hits"].as_array().unwrap().iter().map(|h| h["display"].as_str().unwrap()).collect();
        assert_eq!(hits, ["up.txt"], "only the session's files are searched");
        // Renamed, it stays listed at its new name; deleted, it goes.
        call("file_rename", json!({"from": made, "to": work.join("notes/done.md").to_string_lossy()}));
        let files = call("files", json!({}));
        let names: Vec<&str> = files["files"].as_array().unwrap().iter().map(|f| f["display"].as_str().unwrap()).collect();
        assert_eq!(names, ["notes/done.md", "up.txt"]);
        let done = files["files"][0]["path"].clone();
        call("file_delete", json!({"paths": [done], "permanent": true}));
        let files = call("files", json!({}));
        assert_eq!(files["files"].as_array().unwrap().len(), 1);
        // Kept for the session across a restart.
        let (again, _) = manager(dir.path());
        let files = api::dispatch(&again, "files", &json!({"id": s.id})).unwrap();
        assert_eq!(files["files"][0]["display"], "up.txt");
        m.close(&s.id).unwrap();
    }

    #[test]
    fn a_shell_tab_runs_the_systems_shell() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let s = m.create_shell(Some(dir.path().to_string_lossy().into())).unwrap();
        assert!(s.shell);
        // PowerShell on Windows (cmd when $SHELL says so, as over SSH), the login shell elsewhere.
        let shell = spawn::login_shell().file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let sum: &[u8] = match shell.as_str() {
            "powershell.exe" | "pwsh.exe" => b"6*7\r",
            "cmd.exe" => b"set /a 6*7\r",
            _ => b"echo $((6 * 7))\r",
        };
        m.write(&s.id, sum).unwrap();
        // PowerShell can take several seconds to start on a cold machine.
        let start = std::time::Instant::now();
        while !pty_text(&m, &s.id).contains("42") {
            assert!(start.elapsed() < Duration::from_secs(30), "no 42 in: {:?}", pty_text(&m, &s.id));
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn shell_tabs_run_the_shell_and_ignore_the_mode() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(fake_claude(dir.path())),
            ..Settings::default()
        })
        .unwrap();
        let s = m
            .create_shell(Some(dir.path().to_string_lossy().into()))
            .unwrap();
        assert!(s.shell);
        assert_eq!(
            s.mode,
            Mode::Terminal,
            "a shell is a terminal even in chat mode"
        );
        m.write(&s.id, b"echo $((6 * 7))\r").unwrap();
        wait_for(|| pty_text(&m, &s.id).contains("42"));

        // Switching mode restarts Claude tabs, not shells.
        m.set_settings(Settings {
            mode: Mode::Terminal,
            claude_path: Some(fake_claude(dir.path())),
            ..Settings::default()
        })
        .unwrap();
        assert!(
            pty_text(&m, &s.id).contains("42"),
            "same shell, same output"
        );
        assert_eq!(m.list()[0].status, Status::Ready);

        // Saved as a shell; closed, it isn't offered for reopening.
        let (again, _) = manager(dir.path());
        assert!(again.list()[0].shell);
        m.close(&s.id).unwrap();
        assert!(m.history().is_empty());
    }

    #[cfg(unix)] // a shell-script stand-in for Claude Code
    #[test]
    fn terminal_menus_are_seen_and_answered_by_option() {
        let dir = tempfile::tempdir().unwrap();
        let (m, events) = manager(dir.path());
        // Draws a permission menu, takes keys up to Enter, then clears it and says
        // which option the arrows landed on.
        let claude = dir.path().join("menu-claude");
        fs::write(
            &claude,
            concat!(
                "#!/bin/sh\n",
                "printf 'Bash command\\r\\n  rm -rf build\\r\\n\\r\\nDo you want to proceed?\\r\\n",
                "\\342\\235\\257 1. Yes\\r\\n  2. No\\r\\n'\n",
                "stty raw -echo\n",
                "keys=''\n",
                "while :; do c=$(dd bs=1 count=1 2>/dev/null); [ \"$c\" = \"$(printf '\\r')\" ] && break; keys=\"$keys$c\"; done\n",
                "stty sane\n",
                "downs=$(printf %s \"$keys\" | tr -cd B | wc -c | tr -d ' ')\n",
                "printf '\\033[2J\\033[HCHOSE %s\\r\\n' $((downs + 1))\n",
                "sleep 5\n",
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
        }
        m.set_settings(Settings {
            mode: Mode::Terminal,
            claude_path: Some(claude.to_string_lossy().into()),
            auto_titles: false,
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        wait_for(|| m.list()[0].prompt.is_some());
        let info = &m.list()[0];
        assert_eq!(info.status, Status::Waiting);
        let p = info.prompt.clone().unwrap();
        assert_eq!(p.question, "Do you want to proceed?");
        assert_eq!(p.detail, ["Bash command", "rm -rf build"]);
        assert_eq!(p.options.len(), 2);
        wait_for(|| {
            events.lock().unwrap().iter().any(|e| {
                matches!(
                    e,
                    SessionEvent::Prompt {
                        prompt: Some(_),
                        ..
                    }
                )
            })
        });

        // Only menu keys: not text, not a missing option.
        assert!(m.answer(&s.id, "rm -rf /").is_err());
        assert!(m.answer(&s.id, "7").is_err());
        // A message would land in the menu, so it waits for an answer.
        assert!(m.send(&s.id, "hello").is_err());
        m.answer(&s.id, "2").unwrap();
        wait_for(|| pty_text(&m, &s.id).contains("CHOSE 2"));
        wait_for(|| m.list()[0].prompt.is_none());
        assert_eq!(m.list()[0].status, Status::Ready);
        assert!(m.answer(&s.id, "1").is_err(), "nothing left to answer");

        // A menu still on screen when the tab switches to chat goes with the terminal.
        m.restart(&s.id).unwrap();
        wait_for(|| m.list()[0].prompt.is_some());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(fake_claude(dir.path())),
            auto_titles: false,
            ..Settings::default()
        })
        .unwrap();
        let info = &m.list()[0];
        assert_eq!((info.mode, info.status, info.prompt.clone()), (Mode::Chat, Status::Ready, None));
        m.send(&s.id, "hello").unwrap();
        wait_for(|| m.chat_log(&s.id).unwrap().iter().any(|i| matches!(i, ChatItem::Done { .. })));
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn tabs_and_settings_persist_and_restore_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let claude = fake_claude(dir.path());
        let id = {
            let (m, _) = manager(dir.path());
            m.set_settings(Settings {
                mode: Mode::Chat,
                claude_path: Some(claude),
                ..Settings::default()
            })
            .unwrap();
            let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
            m.rename(&s.id, "Backend").unwrap();
            m.shutdown();
            s.id
        };
        let (m, _) = manager(dir.path());
        let list = m.list();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].id.as_str(), list[0].title.as_str()),
            (id.as_str(), "Backend")
        );
        assert_eq!(
            (list[0].status, list[0].mode),
            (Status::Stopped, Mode::Chat)
        );
        m.ensure(&id).unwrap();
        assert_eq!(m.list()[0].status, Status::Ready);
        m.close(&id).unwrap();
        assert!(m.list().is_empty());
        let (m, _) = manager(dir.path());
        assert!(m.list().is_empty());
    }

    /// The usage counts this test thread made so far, then forgets them.
    fn take_counted() -> Vec<Usage> {
        COUNTED.with(|c| std::mem::take(&mut *c.borrow_mut()))
    }

    #[test]
    fn a_new_session_is_counted_once_and_restarts_restores_and_reopens_are_not_new() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = Some(dir.path().to_string_lossy().to_string());
        let id = {
            let (m, _) = manager(dir.path());
            m.set_settings(Settings { mode: Mode::Chat, claude_path: Some(fake_claude(dir.path())), ..Settings::default() })
                .unwrap();
            take_counted();
            let s = m.create(cwd.clone()).unwrap();
            assert_eq!(take_counted(), [Usage::Started { agent: "claude", memory: true }]);

            // Restarting, or switching mode (which restarts every tab), is the same session.
            m.restart(&s.id).unwrap();
            m.set_settings(Settings { mode: Mode::Terminal, claude_path: Some(fake_claude(dir.path())), ..Settings::default() })
                .unwrap();
            assert_eq!(take_counted(), [], "a restart is not a new session");
            m.shutdown();
            s.id
        };

        // The next launch restores the tab stopped; showing it resumes it, once.
        let (m, _) = manager(dir.path());
        m.ensure(&id).unwrap();
        m.ensure(&id).unwrap();
        assert_eq!(take_counted(), [Usage::Resumed { agent: "claude" }]);

        // Closing it and opening it again from the recent list is a resume too.
        m.close(&id).unwrap();
        m.reopen(&id).unwrap();
        assert_eq!(take_counted(), [Usage::Resumed { agent: "claude" }]);

        // A shell tab is counted by kind, never by anything about it.
        m.create_shell(cwd).unwrap();
        assert_eq!(take_counted(), [Usage::Started { agent: "shell", memory: false }]);
        m.shutdown();
    }

    #[test]
    fn a_session_whose_agent_cannot_start_is_counted_as_failed() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        m.set_settings(Settings { mode: Mode::Chat, claude_path: Some("/nope/claude".into()), ..Settings::default() })
            .unwrap();
        take_counted();
        m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!(
            take_counted(),
            [Usage::Started { agent: "claude", memory: true }, Usage::StartFailed { agent: "claude" }]
        );
    }

    #[test]
    fn agents_added_in_settings_are_counted_as_other() {
        let mut info = new_session_info_for_label();
        assert_eq!(agent_label(&info), "claude");
        info.engine = Some("codex".into());
        assert_eq!(agent_label(&info), "codex");
        info.engine = Some("my-team-agent".into());
        assert_eq!(agent_label(&info), "other");
        info.custom_command = Some("logs".into());
        assert_eq!(agent_label(&info), "command");
        info.shell = true;
        assert_eq!(agent_label(&info), "shell");
    }

    fn new_session_info_for_label() -> SessionInfo {
        SessionInfo {
            id: "x".into(),
            title: "x".into(),
            title_source: TitleSource::Folder,
            cwd: "/".into(),
            mode: Mode::Chat,
            status: Status::Stopped,
            agent: false,
            shell: false,
            prompt: None,
            engine: None,
            engine_session: None,
            worktree: None,
            cli_agent: None,
            claude_agent: None,
            custom_command: None,
            gated: false,
            rev: 0,
        }
    }

    #[test]
    fn missing_claude_reports_instead_of_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some("/nope/claude".into()),
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!(s.status, Status::Exited);
        assert!(
            matches!(&m.chat_log(&s.id).unwrap()[0], ChatItem::Notice { text } if text.contains("not found"))
        );
    }

    #[test]
    fn theme_change_does_not_restart_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let (m, events) = manager(dir.path());
        let claude = fake_claude(dir.path());
        let mut settings = Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            ..Settings::default()
        };
        m.set_settings(settings.clone()).unwrap();
        m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        let before = events.lock().unwrap().len();
        settings.theme = Theme::Dark;
        m.set_settings(settings).unwrap();
        assert_eq!(events.lock().unwrap().len(), before, "no restart events");
        let (m2, _) = manager(dir.path());
        assert_eq!(m2.settings().theme, Theme::Dark, "theme is saved");
    }

    #[test]
    fn old_state_files_without_theme_still_load() {
        let s: Settings = serde_json::from_str(r#"{"mode":"chat"}"#).unwrap();
        assert_eq!((s.mode, s.theme), (Mode::Chat, Theme::System));
    }

    #[test]
    fn worktree_sessions_get_their_own_branch_and_survive_close_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("shop");
        fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git").arg("-C").arg(&repo).args(args).status().unwrap().success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.email=t@example.com", "-c", "user.name=T", "commit", "-q", "--allow-empty", "-m", "start"]);
        let (m, _) = manager(dir.path());
        m.lock().worktree_root = Some(dir.path().join("worktrees"));
        m.set_settings(Settings { mode: Mode::Chat, claude_path: Some(fake_claude(dir.path())), ..Settings::default() }).unwrap();

        let s = m.create_worktree(Some(repo.to_string_lossy().into())).unwrap();
        let wt = s.worktree.clone().expect("a worktree");
        assert_eq!((s.cwd.as_str(), s.title.as_str(), wt.base.as_str()), (wt.path.as_str(), "shop", "main"));
        assert!(wt.branch.starts_with("cs/") && Path::new(&wt.path).join(".git").exists());

        // It's saved, so it comes back after a restart.
        let (m2, _) = manager(dir.path());
        assert_eq!(m2.list().iter().find(|x| x.id == s.id).and_then(|x| x.worktree.clone()), Some(wt.clone()));
        m2.shutdown();

        // Closing with nothing uncommitted removes the folder; reopening brings it back on its branch.
        m.close(&s.id).unwrap();
        assert!(!Path::new(&wt.path).exists());
        let back = m.reopen(&s.id).unwrap();
        assert_eq!(back.worktree, Some(wt.clone()));
        assert!(Path::new(&wt.path).join(".git").exists());

        // Outside a git repo it's refused, and no tab is opened.
        let before = m.list().len();
        assert!(m.create_worktree(Some(dir.path().join("worktrees").to_string_lossy().into())).is_err());
        assert_eq!(m.list().len(), before);
        m.shutdown();
    }

    #[test]
    fn closed_sessions_are_listed_and_can_be_reopened() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            ..Settings::default()
        })
        .unwrap();
        let a = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        let b = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        m.close(&a.id).unwrap();
        // History rows come from Claude's transcripts, which the fake never
        // writes: open tabs still show, closed ones without a conversation don't.
        let h = m.history();
        assert_eq!(
            h.iter()
                .map(|e| (e.id.as_str(), e.open))
                .collect::<Vec<_>>(),
            [(b.id.as_str(), true)]
        );
        // Reopen works from the saved list regardless, and survives a restart.
        let (m2, _) = manager(dir.path());
        assert!(m2.list().iter().all(|s| s.id != a.id));
        let back = m2.reopen(&a.id).unwrap();
        assert_eq!(back.id, a.id);
        assert!(m2.list().iter().any(|s| s.id == a.id));
        assert!(
            m2.reopen(&a.id).is_ok(),
            "reopening an open session returns it"
        );
        m2.close(&a.id).unwrap();
        m2.forget(&a.id).unwrap();
        assert!(m2.forget(&a.id).is_err());
        assert!(m2.reopen(&a.id).is_err());
        m.shutdown();
        m2.shutdown();
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn chat_sessions_name_themselves_and_manual_names_stick() {
        let dir = tempfile::tempdir().unwrap();
        let (m, events) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!(s.title_source, TitleSource::Folder);
        m.send(&s.id, "Can you review the cart totals code? Thanks")
            .unwrap();
        // Quick name at once, then the generated one.
        assert_eq!(m.list()[0].title, "Review the cart totals code");
        wait_for(|| m.list()[0].title == "Cart review");
        assert_eq!(m.list()[0].title_source, TitleSource::Generated);
        // The event is sent after the title is stored (outside the lock): wait for it too.
        wait_for(|| {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SessionEvent::Title { title, .. } if title == "Cart review"))
        });
        // Saved, and a manual name is never replaced.
        m.rename(&s.id, "Mine").unwrap();
        let s2 = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        m.rename(&s2.id, "Also mine").unwrap();
        m.send(&s2.id, "Fix the login bug").unwrap();
        thread::sleep(Duration::from_millis(800));
        let titles: Vec<String> = m.list().into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Mine", "Also mine"]);
        let (m3, _) = manager(dir.path());
        assert_eq!(m3.list()[0].title_source, TitleSource::Manual);
        m.shutdown();
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn chat_permission_requests_wait_for_an_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (m, events) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            auto_titles: false,
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        m.send(&s.id, "needs-permission").unwrap();
        wait_for(|| m.list()[0].status == Status::Waiting);
        let log = m.chat_log(&s.id).unwrap();
        assert!(
            matches!(&log[1], ChatItem::Permission { request_id, decision: None, .. } if request_id == "r1")
        );
        assert!(m.respond(&s.id, "nope", Decision::Allow).is_err());
        m.respond(&s.id, "r1", Decision::Deny).unwrap();
        wait_for(|| {
            m.chat_log(&s.id)
                .unwrap()
                .iter()
                .any(|i| matches!(i, ChatItem::Text { text } if text == "write denied"))
        });
        assert!(matches!(
            &m.chat_log(&s.id).unwrap()[1],
            ChatItem::Permission {
                decision: Some(Decision::Deny),
                ..
            }
        ));
        assert!(
            m.respond(&s.id, "r1", Decision::Allow).is_err(),
            "answered once"
        );
        wait_for(|| m.list()[0].status == Status::Ready);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, SessionEvent::ChatUpdate { seq: 1, .. }))
        );

        m.send(&s.id, "needs-permission again").unwrap();
        wait_for(|| m.list()[0].status == Status::Waiting);
        m.respond(&s.id, "r1", Decision::AllowSession).unwrap();
        wait_for(|| {
            m.chat_log(&s.id)
                .unwrap()
                .iter()
                .any(|i| matches!(i, ChatItem::Text { text } if text == "write allowed"))
        });
        m.shutdown();
    }

    #[cfg(unix)] // runs the shell-script `fake_claude`
    #[test]
    fn naming_can_be_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            auto_titles: false,
            ..Settings::default()
        })
        .unwrap();
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        m.send(&s.id, "Fix the login bug").unwrap();
        thread::sleep(Duration::from_millis(800));
        assert_eq!(
            (m.list()[0].title.clone(), m.list()[0].title_source),
            (s.title, TitleSource::Folder)
        );
        m.shutdown();
    }

    #[test]
    fn saved_state_survives_damage_and_remembers_the_front_tab() {
        let dir = tempfile::tempdir().unwrap();
        let claude = fake_claude(dir.path());
        let (a, b) = {
            let (m, _) = manager(dir.path());
            m.set_settings(Settings {
                mode: Mode::Chat,
                theme: Theme::Dark,
                claude_path: Some(claude),
                ..Settings::default()
            })
            .unwrap();
            let a = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
            let b = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
            m.set_active(&a.id).unwrap();
            assert!(m.set_active("nope").is_err());
            m.rename(&b.id, "Second").unwrap(); // one more save, so the backup is current too
            m.shutdown();
            (a.id, b.id)
        };
        let state = dir.path().join("sessions.json");
        let check = |why: &str| {
            let (m, _) = manager(dir.path());
            let ids: Vec<String> = m.list().into_iter().map(|s| s.id).collect();
            assert_eq!(ids, [a.clone(), b.clone()], "{why}: tabs kept");
            assert_eq!(m.settings().theme, Theme::Dark, "{why}: theme kept");
            assert_eq!(
                m.active().as_deref(),
                Some(a.as_str()),
                "{why}: front tab kept"
            );
        };
        check("normal restart");
        // A torn write (half a file) falls back to the backup and is kept aside.
        let good = fs::read(&state).unwrap();
        fs::write(&state, &good[..good.len() / 2]).unwrap();
        check("damaged file");
        assert!(
            fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().contains("damaged"))
        );
        // A crash between the backup and the swap leaves no main file.
        fs::remove_file(&state).unwrap();
        check("missing file");
    }

    #[test]
    fn keeps_awake_only_with_a_paired_phone() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        m.enable_power();
        assert!(!m.keeping_awake(), "no phone, no keep-awake");
        m.set_has_phone(true);
        assert_eq!(m.keeping_awake(), crate::power::supported());
        m.set_settings(Settings {
            keep_awake: false,
            ..m.settings()
        })
        .unwrap();
        assert!(!m.keeping_awake(), "turned off in Settings");
        m.set_settings(Settings {
            keep_awake: true,
            ..m.settings()
        })
        .unwrap();
        m.set_has_phone(false);
        assert!(!m.keeping_awake(), "phone removed");
        m.shutdown();
    }

    #[test]
    fn list_changes_are_announced() {
        let dir = tempfile::tempdir().unwrap();
        let (m, events) = manager(dir.path());
        let claude = fake_claude(dir.path());
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(claude),
            ..Settings::default()
        })
        .unwrap();
        let count = || {
            events
                .lock()
                .unwrap()
                .iter()
                .filter(|e| matches!(e, SessionEvent::SessionsChanged))
                .count()
        };
        let s = m.create(Some(dir.path().to_string_lossy().into())).unwrap();
        assert_eq!(count(), 1);
        m.close(&s.id).unwrap();
        assert_eq!(count(), 2);
        m.reopen(&s.id).unwrap();
        assert_eq!(count(), 3);
        m.shutdown();
    }

    #[test]
    fn create_rejects_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        assert!(m.create(Some("/definitely/not/here".into())).is_err());
        assert!(m.list().is_empty());
    }

    #[test]
    fn home_names() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(folder_name(&home), "~");
        assert_eq!(folder_name("/a/b/proj"), "proj");
        assert_eq!(expand_home("~/x"), format!("{home}/x"));
        assert_eq!(expand_home("~user"), "~user");
    }

    #[test]
    fn custom_commands_round_trip_in_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let cmds = vec![
            CustomCommand {
                id: "agy-yolo".into(),
                label: "Antigravity".into(),
                command: "agy --agent commonshell --dangerously-skip-permissions".into(),
                cwd: Some("~/code".into()),
            },
            CustomCommand {
                id: "logs".into(),
                label: "Logs".into(),
                command: "tail -f /tmp/app.log".into(),
                cwd: None,
            },
        ];
        m.set_settings(Settings {
            custom_commands: cmds.clone(),
            ..Settings::default()
        })
        .unwrap();
        assert_eq!(m.settings().custom_commands, cmds);

        // Reload from disk and verify JSON omits `cwd` when None.
        let raw = fs::read_to_string(dir.path().join("sessions.json")).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(parsed["settings"]["custom_commands"][1].get("cwd").is_none());

        let (again, _) = manager(dir.path());
        assert_eq!(again.settings().custom_commands, cmds);
    }

    #[test]
    fn create_command_rejects_unknown_id() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path());
        let err = m.create_command(None, "does-not-exist").unwrap_err();
        assert!(format!("{err:#}").contains("does-not-exist"));
        assert!(m.list().is_empty());
        // Also through the JSON API dispatch.
        assert!(api::dispatch(&m, "create_command", &json!({"id": "nope", "cwd": null})).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn create_command_runs_shell_command_and_ignores_mode() {
        let dir = tempfile::tempdir().unwrap();
        let cmd_dir = dir.path().join("cmd-dir");
        fs::create_dir(&cmd_dir).unwrap();
        let (m, _) = manager(dir.path());
        let marker = dir.path().join("ran.txt");
        let cmd = CustomCommand {
            id: "greet".into(),
            label: "Greeter".into(),
            command: format!(
                "echo HI_CUSTOM; pwd; echo run >> '{}'; exit 7",
                marker.display()
            ),
            cwd: Some(cmd_dir.to_string_lossy().into()),
        };
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(fake_claude(dir.path())),
            custom_commands: vec![cmd.clone()],
            ..Settings::default()
        })
        .unwrap();

        // Uses command's cwd when explicit cwd is None, and runs in Terminal mode even in Chat mode.
        let s = m.create_command(None, "greet").unwrap();
        assert_eq!(s.mode, Mode::Terminal);
        assert_eq!(s.custom_command.as_deref(), Some("greet"));
        assert!(!s.shell && !s.agent);
        assert_eq!(s.cwd, cmd_dir.to_string_lossy());

        wait_for(|| m.list()[0].status == Status::Exited);
        let out = pty_text(&m, &s.id);
        assert!(out.contains("HI_CUSTOM"), "missing output: {out}");
        assert!(
            out.contains("[Greeter exited with code 7]"),
            "missing exit banner: {out}"
        );

        // Restart re-runs the command.
        m.restart(&s.id).unwrap();
        wait_for(|| {
            fs::read_to_string(&marker)
                .map(|t| t.lines().count() >= 2)
                .unwrap_or(false)
        });
        wait_for(|| m.list()[0].status == Status::Exited);

        // Long-running custom command is NOT restarted on global mode switch.
        let sleeper = CustomCommand {
            id: "sleeper".into(),
            label: "Sleeper".into(),
            command: "echo SLEEPER_UP; sleep 30".into(),
            cwd: None,
        };
        m.set_settings(Settings {
            mode: Mode::Chat,
            claude_path: Some(fake_claude(dir.path())),
            custom_commands: vec![cmd, sleeper],
            ..Settings::default()
        })
        .unwrap();
        let s2 = api::dispatch(
            &m,
            "create_command",
            &json!({"id": "sleeper", "cwd": dir.path().to_string_lossy()}),
        )
        .unwrap();
        let s2_id = s2["session"]["id"].as_str().unwrap().to_string();
        wait_for(|| pty_text(&m, &s2_id).contains("SLEEPER_UP"));
        let before = pty_text(&m, &s2_id);

        // Switch global mode to Terminal: custom command tab must stay untouched.
        m.set_settings(Settings {
            mode: Mode::Terminal,
            ..m.settings()
        })
        .unwrap();
        assert_eq!(pty_text(&m, &s2_id), before);
        assert_eq!(
            m.list().into_iter().find(|x| x.id == s2_id).unwrap().status,
            Status::Ready
        );

        // Saved and restored with custom_command set and Mode::Terminal.
        let (again, _) = manager(dir.path());
        let restored = again.list().into_iter().find(|x| x.id == s2_id).unwrap();
        assert_eq!(restored.custom_command.as_deref(), Some("sleeper"));
        assert_eq!(restored.mode, Mode::Terminal);
        assert!(!restored.agent && !restored.shell);
        m.shutdown();
    }
}
