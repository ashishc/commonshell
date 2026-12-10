//! `cs-muse`: an AI agent's link to a Commonshell Mac, as a peer on the same
//! encrypted P2P network as the phone (iroh: QUIC with each side's key, hole
//! punching, relay fallback). No server and no hosted API.
//!
//! The Mac lets an agent submit tasks and read their own results, nothing
//! else (see `cs_remote::AgentServer` and P2P_PROTOCOL.md).
//!
//! ```text
//! cs-muse pair                    # pairing code on stdin (or COMMONSHELL_PAIR_CODE)
//! cs-muse run --title T --prompt P [--agent auto|claude|antigravity] [--context C | --context-file F]
//! cs-muse run --continue TASK --prompt P   # same session as TASK
//! cs-muse close TASK [--force]    # close a task (and its chain) once done
//! cs-muse mcp                     # a local MCP server (stdio) for the agent
//! ```

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use cs_web::{Device, Invite, Mac, RelayChoice, Session, own_relays_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod mcp;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_secs(2);

#[derive(Parser)]
#[command(name = "cs-muse", version, about = "Hand a Commonshell Mac tasks over its encrypted P2P link")]
struct Cli {
    /// Where this agent's identity is kept (default: $CS_MUSE_HOME, else
    /// ~/.config/commonshell-muse, or %APPDATA%\commonshell-muse on Windows).
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Pair with a Mac. Reads the pairing code (Settings → Phone → Copy
    /// pairing code) from COMMONSHELL_PAIR_CODE or stdin, never the command line.
    Pair {
        /// The name the Mac shows for this agent, and on its task tabs.
        #[arg(long, default_value = "Muse")]
        name: String,
    },
    /// Without a pairing code: make this agent's key (kept if it exists) and
    /// print its public agent ID, for the Mac's owner to add to the Mac's
    /// agents (`sync/agents.json`). With `--mac`, also remember which Mac.
    Init {
        /// The Mac's peer ID (public; 64 hex characters).
        #[arg(long)]
        mac: Option<String>,
        #[arg(long, default_value = "Mac")]
        mac_name: String,
    },
    /// Submit a task, wait for it, and print the result.
    Run {
        #[command(flatten)]
        task: TaskArgs,
        /// Give up waiting after this many seconds (the task keeps running).
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
        /// Print the final status as JSON instead of the result text.
        #[arg(long)]
        json: bool,
        /// Allow the task's permission prompts yourself instead of waiting for
        /// a tap on the Mac, as far as the Mac's owner granted it (see `answer`).
        #[arg(long)]
        approve: bool,
    },
    /// Submit a task and print its id and status as JSON, without waiting.
    Submit {
        #[command(flatten)]
        task: TaskArgs,
    },
    /// A task's status (and its result once done), as JSON.
    Status {
        task: String,
        /// Wait until it is done or failed.
        #[arg(long)]
        wait: bool,
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
        /// While waiting, allow the task's permission prompts yourself (see `answer`).
        #[arg(long)]
        approve: bool,
    },
    /// Answer a permission prompt of one of this agent's tasks, for the Mac's
    /// owner, once. Works only if they granted it (`approve_prompts` in
    /// `agents/access.json` on the Mac); the Mac refuses "for the session",
    /// risky and blocked commands, which keep waiting for them. Prints JSON.
    Answer {
        task: String,
        decision: Answer,
        /// The prompt's `request_id` (from `status`); default: the open one.
        #[arg(long)]
        request: Option<String>,
    },
    /// This agent's tasks, as JSON.
    Tasks,
    /// Close one of this agent's tasks once you have decided its work is
    /// done: its tab on the Mac closes and its agent stops. The Mac never does
    /// this by itself. Follow-ups made with --continue share the session,
    /// so this closes the whole chain. Prints JSON.
    Close {
        task: String,
        /// If the task is still working on a turn, stop that turn first
        /// (as the stop button does) instead of refusing.
        #[arg(long)]
        force: bool,
    },
    /// Check the link: reach the Mac and say how (direct or relay).
    Ping,
    /// Serve the Model Context Protocol on stdin/stdout, for the agent to call.
    Mcp,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
enum Answer {
    Allow,
    Deny,
}

impl Answer {
    fn name(self) -> &'static str {
        match self {
            Answer::Allow => "allow",
            Answer::Deny => "deny",
        }
    }
}

/// The agent-protocol call that answers a prompt.
/// `input_sha256` (from the prompt's `waiting_for` or `prompts`) binds the
/// answer to the input this agent saw: the Mac refuses it if the prompt changed.
pub fn answer_args(task: &str, decision: &str, request: Option<&str>, input_sha256: Option<&str>) -> Value {
    let mut args = json!({ "task": task, "decision": decision });
    if let Some(r) = request {
        args["request_id"] = json!(r);
    }
    if let Some(h) = input_sha256 {
        args["input_sha256"] = json!(h);
    }
    args
}

#[derive(Clone, Copy, Default, PartialEq, clap::ValueEnum)]
enum Agent {
    #[default]
    Auto,
    Claude,
    Antigravity,
}

impl Agent {
    fn name(self) -> &'static str {
        match self {
            Agent::Auto => "auto",
            Agent::Claude => "claude",
            Agent::Antigravity => "antigravity",
        }
    }
}

/// One line on who did the task, if Claude's limit came into it.
/// What a prompt asks for, for a person to read: the command, else the tool.
fn prompt_label(waiting_for: &Value, answered: &Value) -> String {
    let tool = waiting_for["tool"].as_str().or(answered["tool"].as_str()).unwrap_or("a tool");
    match waiting_for["input"]["command"].as_str() {
        Some(c) => format!("{tool} `{c}`"),
        None => tool.to_string(),
    }
}

pub fn fallback_note(status: &Value) -> Option<String> {
    let f = status["fallback"].as_object()?;
    let reason = f.get("reason")?.as_str()?;
    Some(match f.get("error").and_then(Value::as_str) {
        None => format!("Claude reached its limit ({reason}); Antigravity took this task over."),
        Some(e) => format!("Claude reached its limit ({reason}), and Antigravity could not take over: {e}"),
    })
}

#[derive(clap::Args)]
struct TaskArgs {
    /// Required for a new task; a follow-up keeps its task's title unless given.
    #[arg(long, required_unless_present = "continue_task")]
    title: Option<String>,
    #[arg(long)]
    prompt: String,
    /// Follow up one of this agent's tasks in the same agent session on the
    /// Mac (same tab, so the agent has the conversation so far) instead of
    /// starting a new session. Gives a new task id for the follow-up.
    #[arg(long = "continue", value_name = "TASK")]
    continue_task: Option<String>,
    /// Who does it: `auto` is Claude, and Antigravity if Claude's usage limit
    /// is used up; `claude` or `antigravity` is that one only. A follow-up
    /// stays with its task's agent.
    #[arg(long, value_enum, default_value_t, conflicts_with = "continue_task")]
    agent: Agent,
    /// Background the Mac's agent should know.
    #[arg(long, conflicts_with = "context_file")]
    context: Option<String>,
    /// Read the context from a file (`-` for stdin).
    #[arg(long)]
    context_file: Option<PathBuf>,
}

impl TaskArgs {
    fn json(&self) -> Result<Value> {
        let context = match (&self.context, &self.context_file) {
            (Some(c), _) => c.clone(),
            (None, Some(p)) if p.as_os_str() == "-" => {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s)?;
                s
            }
            (None, Some(p)) => std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?,
            (None, None) => String::new(),
        };
        let mut args = json!({"prompt": self.prompt, "context": context});
        if let Some(title) = &self.title {
            args["title"] = json!(title);
        }
        if let Some(task) = &self.continue_task {
            args["task"] = json!(task);
        }
        if self.agent != Agent::Auto {
            args["agent"] = json!(self.agent.name());
        }
        Ok(args)
    }

    /// The Mac's command: `continue` for a follow-up, else `submit`.
    fn command(&self) -> &'static str {
        if self.continue_task.is_some() { "continue" } else { "submit" }
    }
}

/// This agent's key and the Mac it paired with. The key is the secret that
/// lets it in: the file is readable by this user only.
#[derive(Serialize, Deserialize)]
struct Identity {
    /// Hex of the 32-byte iroh secret key.
    secret: String,
    /// Unset until paired (`pair`) or told the Mac's ID (`init --mac`).
    #[serde(default)]
    mac: Option<Mac>,
}

fn home(arg: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(dir) = arg.or_else(|| std::env::var_os("CS_MUSE_HOME").filter(|d| !d.is_empty()).map(PathBuf::from)) {
        return Ok(dir);
    }
    if cfg!(windows)
        && let Some(app) = std::env::var_os("APPDATA")
    {
        return Ok(PathBuf::from(app).join("commonshell-muse"));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
        .context("cannot find a home folder; set CS_MUSE_HOME")?;
    Ok(base.join("commonshell-muse"))
}

fn identity_path(home: &std::path::Path) -> PathBuf {
    home.join("identity.json")
}

fn save_identity(home: &std::path::Path, id: &Identity) -> Result<()> {
    std::fs::create_dir_all(home)?;
    let path = identity_path(home);
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let bytes = serde_json::to_vec_pretty(id)?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700))?;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(&bytes)?;
    }
    #[cfg(not(unix))]
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn load_identity(home: &std::path::Path) -> Result<Identity> {
    let path = identity_path(home);
    let bytes = std::fs::read(&path)
        .with_context(|| format!("not paired yet ({} is missing): run `cs-muse pair` first", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("{} is damaged; pair again", path.display()))
}

fn relays_for(relays: Option<cs_web::Relays>) -> RelayChoice {
    match relays {
        Some(r) => RelayChoice::Own(r),
        None => RelayChoice::N0,
    }
}

fn parse_secret(hex: &str) -> Result<[u8; 32]> {
    let hex = hex.trim();
    if hex.len() != 64 {
        bail!("bad key in identity file");
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).context("bad key in identity file")?;
    }
    Ok(out)
}

/// The pairing code, from the environment or stdin; never echoed or logged.
fn read_code() -> Result<String> {
    if let Some(code) = std::env::var("COMMONSHELL_PAIR_CODE").ok().filter(|c| !c.trim().is_empty()) {
        return Ok(code.trim().to_string());
    }
    if std::io::stdin().is_terminal() {
        eprintln!("Paste the pairing code from Commonshell (Settings → Phone → Copy pairing code), then press Enter:");
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let code = line.trim().to_string();
    if code.is_empty() {
        bail!("no pairing code given (stdin or COMMONSHELL_PAIR_CODE)");
    }
    Ok(code)
}

/// Pair with the Mac the code came from and save the identity. Keeps the key
/// made by `init`, if any, so the agent ID stays the same.
async fn pair(home: &std::path::Path, code: &str, name: &str) -> Result<Mac> {
    let invite = Invite::decode(code)?;
    let kept = load_identity(home).ok().map(|i| parse_secret(&i.secret)).transpose()?;
    let device =
        Device::start_relays(kept, relays_for(own_relays_of(&invite.addr, invite.relay_token.clone()))).await?;
    let mac = device.pair_agent(code, name).await;
    if let Ok(mac) = &mac {
        let secret: String = device.secret().iter().map(|b| format!("{b:02x}")).collect();
        save_identity(home, &Identity { secret, mac: Some(mac.clone()) })?;
    }
    device.close().await;
    mac
}

/// True once this agent knows which Mac it talks to (paired, or `init --mac`).
fn is_paired(home: &std::path::Path) -> bool {
    load_identity(home).is_ok_and(|i| i.mac.is_some())
}

/// For `cs-muse mcp` started by an app (the Claude Desktop extension): pair
/// first if there is no Mac yet and COMMONSHELL_PAIR_CODE is set. Once paired
/// the code is ignored (it is one-use), so it can stay in the app's settings.
pub async fn pair_from_env(home: &std::path::Path) -> Result<()> {
    if is_paired(home) {
        return Ok(());
    }
    // An app may pass an unset setting through as "" or as its "${...}" placeholder.
    let set = |v: &String| !v.trim().is_empty() && !v.trim_start().starts_with("${");
    let Some(code) = std::env::var("COMMONSHELL_PAIR_CODE").ok().filter(set) else {
        if identity_path(home).exists() {
            return Ok(()); // made by `init` without --mac: Link::open says what to do
        }
        bail!(
            "not paired with a Mac yet. In Commonshell on the Mac, open Settings → Phone → Copy pairing code, \
             then paste it into the extension's Pairing code setting (or run `cs-muse pair`)"
        );
    };
    let name = std::env::var("CS_MUSE_NAME").ok().filter(set).unwrap_or_else(|| "Muse".into());
    pair(home, code.trim(), name.trim()).await.map(|_| ()).context(
        "pairing with the Mac failed: the pairing code may have expired (10 minutes, one use). \
         Copy a new one in Commonshell (Settings → Phone → Copy pairing code) and paste it into the extension's settings",
    )
}

/// A link to the paired Mac, reconnecting when it drops.
pub struct Link {
    device: Device,
    mac: Mac,
    session: Option<Session>,
}

impl Link {
    async fn open(home: &std::path::Path) -> Result<Self> {
        let id = load_identity(home)?;
        let mac = id.mac.context("no Mac yet: run `cs-muse pair`, or `cs-muse init --mac <peer id>`")?;
        let device = Device::start_relays(Some(parse_secret(&id.secret)?), relays_for(mac.relays.clone())).await?;
        Ok(Self { device, mac, session: None })
    }

    async fn session(&mut self) -> Result<&Session> {
        if self.session.as_ref().is_none_or(|s| s.is_closed()) {
            let s = self
                .device
                .connect_agent(&self.mac.addr, CONNECT_TIMEOUT)
                .await
                .with_context(|| format!("could not reach {} (is Commonshell running there?)", self.mac.name))?;
            self.session = Some(s);
        }
        Ok(self.session.as_ref().expect("just connected"))
    }

    pub async fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        let result = self.session().await?.call(name, args.clone(), None).await;
        match result {
            // The connection dropped (laptop slept, network changed): once more.
            Err(_) if self.session.as_ref().is_some_and(|s| s.is_closed() && !s.was_refused()) => {
                self.session = None;
                self.session().await?.call(name, args, None).await
            }
            r => r,
        }
    }

    /// Poll the task until it is done or failed, or `limit` passes (then the
    /// last status, still running). With `approve`, each prompt the task waits
    /// on is allowed once over the link; one the Mac won't let this agent
    /// allow is left for the person, and said so.
    pub async fn wait(&mut self, task: &str, limit: Duration, approve: bool) -> Result<Value> {
        let start = Instant::now();
        let mut said_waiting = false;
        let mut tried: Vec<String> = Vec::new();
        let mut approve = approve;
        let mut refused: Option<String> = None;
        loop {
            let mut status = self.call("status", json!({ "task": task })).await?;
            match status["status"].as_str() {
                Some("running") => {}
                Some("waiting") => {
                    let request = status["waiting_for"]["request_id"].as_str().map(str::to_string);
                    let mut left = true;
                    if approve && let Some(r) = request.filter(|r| !tried.contains(r)) {
                        tried.push(r.clone());
                        match self.call("answer_prompt", answer_args(task, "allow", Some(&r), status["waiting_for"]["input_sha256"].as_str())).await {
                            Ok(a) => {
                                left = false;
                                eprintln!("Allowed {} for the task.", prompt_label(&status["waiting_for"], &a));
                            }
                            Err(e) => {
                                let e = format!("{e:#}");
                                if e.contains("not available to an agent") {
                                    approve = false;
                                    eprintln!("Commonshell on {} is too old to let this agent answer prompts.", self.mac.name);
                                } else {
                                    let what = prompt_label(&status["waiting_for"], &Value::Null);
                                    eprintln!("Could not allow {what}: {e}");
                                    refused = Some(format!("{what}: {e}"));
                                }
                            }
                        }
                    }
                    if left && !said_waiting {
                        said_waiting = true;
                        eprintln!("The task is waiting for a permission answer on {}.", self.mac.name);
                    }
                }
                _ => return Ok(status),
            }
            if start.elapsed() >= limit {
                // Why it still waits, for whoever reads the status (an MCP caller).
                if let Some(r) = refused.filter(|_| status["status"] == "waiting") {
                    status["not_allowed"] = json!(r);
                }
                return Ok(status);
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn close(&self) {
        if let Some(s) = &self.session {
            s.close();
        }
        self.device.close().await;
    }
}

fn print(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
}

#[tokio::main]
async fn main() {
    if let Err(e) = run(Cli::parse()).await {
        eprintln!("cs-muse: {e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let home = home(cli.home)?;
    match cli.command {
        Command::Pair { name } => {
            let mac = pair(&home, &read_code()?, &name).await?;
            eprintln!("Paired with {} as {name:?}. Identity saved to {}.", mac.name, identity_path(&home).display());
        }
        Command::Init { mac, mac_name } => {
            let mut identity = match load_identity(&home) {
                Ok(i) => i,
                Err(_) if !identity_path(&home).exists() => {
                    let device = Device::start_relays(None, RelayChoice::Off).await?;
                    let secret = device.secret().iter().map(|b| format!("{b:02x}")).collect();
                    device.close().await;
                    Identity { secret, mac: None }
                }
                Err(e) => return Err(e),
            };
            if let Some(id) = mac {
                let id = id.trim().to_lowercase();
                if id.len() != 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                    bail!("--mac must be the Mac's peer ID: 64 hex characters");
                }
                // ID only: iroh finds the Mac's relay and addresses by its ID.
                let mac: Mac =
                    serde_json::from_value(json!({"id": id, "name": mac_name, "addr": {"id": id, "addrs": []}}))?;
                identity.mac = Some(mac);
            }
            save_identity(&home, &identity)?;
            let device = Device::start_relays(Some(parse_secret(&identity.secret)?), RelayChoice::Off).await?;
            print(&json!({
                "agent_id": device.id(),
                "mac": identity.mac.as_ref().map(|m| &m.id),
                "identity": identity_path(&home),
            }));
            device.close().await;
        }
        Command::Ping => {
            let mut link = Link::open(&home).await?;
            let started = Instant::now();
            let tasks = link.call("tasks", json!({})).await?;
            let path = link.session().await?.path();
            print(&json!({
                "mac": link.mac.name,
                "mac_id": link.mac.id,
                "agent_id": link.device.id(),
                "path": path,
                "round_trip_ms": started.elapsed().as_millis() as u64,
                "tasks": tasks["tasks"].as_array().map_or(0, Vec::len),
            }));
            link.close().await;
        }
        Command::Submit { task } => {
            let wanted = task.agent;
            let mut link = Link::open(&home).await?;
            let submitted = link.call(task.command(), task.json()?).await?;
            if wanted == Agent::Antigravity && submitted["agent"] != wanted.name() {
                eprintln!("Commonshell on {} is too old to choose an agent: Claude is doing this task.", link.mac.name);
            }
            print(&submitted);
            link.close().await;
        }
        Command::Status { task, wait, timeout, approve } => {
            let mut link = Link::open(&home).await?;
            let status = match wait {
                true => link.wait(&task, Duration::from_secs(timeout), approve).await?,
                false => link.call("status", json!({ "task": task })).await?,
            };
            print(&status);
            link.close().await;
        }
        Command::Tasks => {
            let mut link = Link::open(&home).await?;
            print(&link.call("tasks", json!({})).await?);
            link.close().await;
        }
        Command::Answer { task, decision, request } => {
            let mut link = Link::open(&home).await?;
            print(&link.call("answer_prompt", answer_args(&task, decision.name(), request.as_deref(), None)).await?);
            link.close().await;
        }
        Command::Close { task, force } => {
            let mut link = Link::open(&home).await?;
            print(&link.call("close", json!({ "task": task, "force": force })).await?);
            link.close().await;
        }
        Command::Run { task, timeout, json, approve } => {
            let wanted = task.agent;
            let mut link = Link::open(&home).await?;
            let submitted = link.call(task.command(), task.json()?).await?;
            let id = submitted["task"].as_str().context("the Mac sent no task id")?.to_string();
            let path = link.session().await?.path();
            eprintln!("Task {id} submitted to {} ({path}).", link.mac.name);
            if wanted == Agent::Antigravity && submitted["agent"] != wanted.name() {
                eprintln!("Commonshell on {} is too old to choose an agent: Claude is doing this task.", link.mac.name);
            }
            let status = link.wait(&id, Duration::from_secs(timeout), approve).await?;
            link.close().await;
            if let Some(note) = fallback_note(&status) {
                eprintln!("{note}");
            }
            if json {
                print(&status);
            } else if let Some(result) = status["result"].as_str() {
                println!("{result}");
            }
            match status["status"].as_str() {
                Some("done") => {}
                Some("running" | "waiting") => bail!(
                    "still {} after {timeout} s; check later with `cs-muse status {id}`",
                    status["status"].as_str().unwrap_or_default()
                ),
                other => bail!("task {}", other.unwrap_or("ended")),
            }
        }
        Command::Mcp => mcp::serve(home).await?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_names_its_task_decision_and_prompt() {
        assert_eq!(answer_args("t1", "allow", None, None), json!({"task": "t1", "decision": "allow"}));
        assert_eq!(
            answer_args("t1", "deny", Some("r2"), None),
            json!({"task": "t1", "decision": "deny", "request_id": "r2"})
        );
        assert_eq!(
            answer_args("t1", "allow", Some("r2"), Some("ab12")),
            json!({"task": "t1", "decision": "allow", "request_id": "r2", "input_sha256": "ab12"})
        );
        assert_eq!(Answer::Allow.name(), "allow");
        assert_eq!(Answer::Deny.name(), "deny");
    }

    #[test]
    fn a_prompt_reads_as_its_command_or_tool() {
        let bash = json!({"tool": "Bash", "request_id": "r1", "input": {"command": "cargo test"}});
        assert_eq!(prompt_label(&bash, &Value::Null), "Bash `cargo test`");
        let read = json!({"tool": "Read", "input": {"file_path": "x"}});
        assert_eq!(prompt_label(&read, &Value::Null), "Read");
        assert_eq!(prompt_label(&Value::Null, &json!({"tool": "Edit"})), "Edit");
    }
}
