//! Codex as a Commonshell agent.
//!
//! - Chat mode: Codex has no ACP mode, but `codex app-server` speaks its own
//!   JSON-RPC on stdio. [`serve`] (run as `cs codex-acp`) sits between
//!   Commonshell's ACP client and the app server, so chat tabs run the
//!   person's own Codex install, with its own config and login,
//!   instead of a separately downloaded adapter.
//! - Terminal mode: [`agent_args`] gives Codex's own terminal UI Commonshell's
//!   MCP server, the note as developer instructions and recall hooks, all as
//!   `-c` flags for this launch only, so `~/.codex` is never changed. Codex
//!   runs a hook only once its hash is trusted; [`trust_args`] trusts exactly
//!   these hooks (never `--dangerously-bypass-hook-trust`, which would trust
//!   every hook).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::acp::McpServer;

/// Codex's engine id.
pub const ID: &str = "codex";

// ---------------------------------------------------------------- terminal mode

/// `s` as a TOML basic string.
pub fn toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|s| toml_str(s)).collect::<Vec<_>>().join(","))
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// One MCP server as a Codex `mcp_servers.<name>` table (inline TOML).
fn mcp_table(s: &McpServer) -> String {
    format!(
        "{{command={},args={},env={{CS_AGENT_ENGINE=\"codex\"}}}}",
        toml_str(&s.command),
        toml_list(&s.args)
    )
}

/// Codex's events and the `cs memory hook` event each runs. After a
/// compaction the summary replaces what was recalled: recall it again.
const HOOKS: [(&str, &str); 3] = [
    ("SessionStart", "session-start"),
    ("UserPromptSubmit", "prompt"),
    ("PostCompact", "session-start"),
];

/// `-c` flags that make Codex's terminal UI a Commonshell agent: the
/// servers, the note, and (when Commonshell's own server is there) recall
/// hooks. Empty when there is nothing to add.
pub fn agent_args(note: &str, mcp: &[McpServer]) -> Vec<String> {
    let mut out = Vec::new();
    let mut set = |kv: String| {
        out.push("-c".to_string());
        out.push(kv);
    };
    for s in mcp {
        set(format!("mcp_servers.{}={}", s.name, mcp_table(s)));
    }
    if !note.trim().is_empty() {
        set(format!("developer_instructions={}", toml_str(note)));
    }
    if let Some(cs) = mcp.iter().find(|s| s.name == "commonshell") {
        for (event, hook) in HOOKS {
            let command = format!("{} memory hook {hook} --plain", sh_quote(&cs.command));
            set(format!(
                "hooks.{event}=[{{hooks=[{{type=\"command\",command={}}}]}}]",
                toml_str(&command)
            ));
        }
    }
    out
}

/// `flags` (from [`agent_args`]) plus the `-c hooks.state=…` flag that
/// trusts their hooks, and only those, by the key and hash Codex reports for
/// them. If Codex can't say, the hooks are left out (Codex would skip them
/// anyway) and the servers and note still go in.
pub fn trust_args(codex: &Path, flags: &[String], cwd: &Path) -> Vec<String> {
    let is_hook = |kv: &str| kv.starts_with("hooks.");
    if !flags.iter().any(|a| is_hook(a)) {
        return flags.to_vec();
    }
    match trust_flag(codex, flags, cwd) {
        Ok(trust) => {
            let mut out = flags.to_vec();
            out.extend(["-c".to_string(), trust]);
            out
        }
        Err(e) => {
            eprintln!("Codex hooks not trusted, starting Codex without recall hooks: {e:#}");
            flags
                .chunks(2)
                .filter(|p| !(p.len() == 2 && is_hook(&p[1])))
                .flatten()
                .cloned()
                .collect()
        }
    }
}

fn trust_flag(codex: &Path, flags: &[String], cwd: &Path) -> Result<String> {
    let hooks = list_hooks(codex, flags, cwd)?;
    let ours: Vec<String> = hooks
        .iter()
        .filter(|h| h["source"] == "sessionFlags")
        .filter_map(|h| {
            Some(format!(
                "{}={{trusted_hash={}}}",
                toml_str(h["key"].as_str()?),
                toml_str(h["currentHash"].as_str()?)
            ))
        })
        .collect();
    if ours.is_empty() {
        bail!("Codex did not list Commonshell's hooks");
    }
    Ok(format!("hooks.state={{{}}}", ours.join(",")))
}

/// The hooks Codex would run in `cwd` with `args`, from its app server.
fn list_hooks(codex: &Path, args: &[String], cwd: &Path) -> Result<Vec<Value>> {
    let mut child = Command::new(codex)
        .arg("app-server")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", codex.display()))?;
    let mut stdin = child.stdin.take().context("no stdin")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    let mut send = |m: Value| writeln!(stdin, "{m}").and_then(|_| stdin.flush());
    let result = (|| {
        send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"clientInfo": {"name": "commonshell", "version": env!("CARGO_PKG_VERSION")}}}))?;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let line = rx.recv_timeout(left).map_err(|_| anyhow!("Codex did not answer"))?;
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            if m["id"] == 1 {
                send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))?;
                send(json!({"jsonrpc": "2.0", "id": 2, "method": "hooks/list", "params": {"cwds": [cwd]}}))?;
            } else if m["id"] == 2 {
                if let Some(e) = m.get("error") {
                    bail!("hooks/list: {e}");
                }
                return Ok(m["result"]["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|d| d["hooks"].as_array().cloned().unwrap_or_default())
                    .collect());
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Terminal-mode flags for Commonshell's YOLO permission mode.
pub fn with_yolo(args: &[String], yolo: bool) -> Vec<String> {
    let mut out = args.to_vec();
    let chose = args.iter().any(|a| {
        a == "--dangerously-bypass-approvals-and-sandbox"
            || a == "--yolo"
            || a.starts_with("-a")
            || a.starts_with("--ask-for-approval")
    });
    if yolo && !chose {
        out.push("--dangerously-bypass-approvals-and-sandbox".into());
    }
    out
}

/// `codex` arguments that pick this tab's conversation up again.
pub fn with_resume(args: &[String], session: Option<&str>) -> Vec<String> {
    match (session, args.iter().any(|a| a == "resume" || a == "fork")) {
        (Some(s), false) => {
            let mut out = vec!["resume".to_string(), s.to_string()];
            out.extend(args.iter().cloned());
            out
        }
        _ => args.to_vec(),
    }
}

// ---------------------------------------------------------------- the ACP bridge

/// How the bridge asks Codex to run commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Policy {
    /// Ask before anything that isn't a known-safe read, inside Codex's
    /// workspace-write sandbox; Commonshell's grader answers or asks.
    #[default]
    Ask,
    /// Never ask, no sandbox (Commonshell's YOLO mode).
    Yolo,
}

impl Policy {
    pub fn for_yolo(yolo: bool) -> Self {
        if yolo { Policy::Yolo } else { Policy::Ask }
    }

    fn thread_params(self) -> Value {
        match self {
            Policy::Ask => json!({"approvalPolicy": "untrusted", "sandbox": "workspace-write"}),
            Policy::Yolo => json!({"approvalPolicy": "never", "sandbox": "danger-full-access"}),
        }
    }
}

/// ACP's MCP servers (`session/new`) as Codex's `mcp_servers` config.
pub fn mcp_config(servers: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for s in servers.as_array().into_iter().flatten() {
        let (Some(name), Some(command)) = (s["name"].as_str(), s["command"].as_str()) else {
            continue;
        };
        let env: serde_json::Map<String, Value> = s["env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| Some((e["name"].as_str()?.to_string(), e["value"].clone())))
            .collect();
        let mut t = json!({"command": command, "args": s["args"].clone()});
        if !t["args"].is_array() {
            t["args"] = json!([]);
        }
        if !env.is_empty() {
            t["env"] = Value::Object(env);
        }
        out.insert(name.to_string(), t);
    }
    Value::Object(out)
}

/// An ACP prompt's content blocks as Codex user input.
pub fn input(prompt: &Value) -> Vec<Value> {
    prompt
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| match b["type"].as_str() {
            Some("text") => b["text"].as_str().map(|t| json!({"type": "text", "text": t})),
            Some("resource") => b["resource"]["text"].as_str().map(|t| json!({"type": "text", "text": t})),
            Some("resource_link") => b["uri"].as_str().map(|u| json!({"type": "text", "text": format!("[{u}]")})),
            _ => None,
        })
        .collect()
}

fn status(s: &Value) -> &'static str {
    match s.as_str() {
        Some("completed") => "completed",
        Some("failed") | Some("declined") => "failed",
        Some("inProgress") => "in_progress",
        _ => "pending",
    }
}

fn text_content(text: &str) -> Value {
    json!([{"type": "content", "content": {"type": "text", "text": text}}])
}

/// What a Codex tool item is, as ACP's `tool_call` fields (without status).
fn call_fields(item: &Value) -> Option<Value> {
    let id = item["id"].as_str()?;
    Some(match item["type"].as_str()? {
        "commandExecution" => json!({
            "toolCallId": id, "kind": "execute",
            "title": item["command"].as_str().unwrap_or("command"),
            "rawInput": {"command": item["command"], "cwd": item["cwd"]},
        }),
        "fileChange" => {
            let paths: Vec<&str> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["path"].as_str())
                .collect();
            let mut raw = json!({"changes": item["changes"]});
            if let Some(first) = paths.first() {
                raw["path"] = json!(first);
            }
            json!({
                "toolCallId": id, "kind": "edit",
                "title": if paths.is_empty() { "Edit files".to_string() } else { format!("Edit {}", paths.join(", ")) },
                "rawInput": raw,
                "locations": paths.iter().map(|p| json!({"path": p})).collect::<Vec<_>>(),
            })
        }
        "mcpToolCall" => json!({
            "toolCallId": id, "kind": "other",
            "title": format!("{}.{}", item["server"].as_str().unwrap_or("mcp"), item["tool"].as_str().unwrap_or("tool")),
            "rawInput": item["arguments"],
        }),
        "dynamicToolCall" => json!({
            "toolCallId": id, "kind": "other",
            "title": item["tool"].as_str().unwrap_or("tool"),
            "rawInput": item["arguments"],
        }),
        "webSearch" => json!({
            "toolCallId": id, "kind": "fetch",
            "title": format!("Search the web: {}", item["query"].as_str().unwrap_or_default()),
            "rawInput": {"query": item["query"]},
        }),
        _ => return None,
    })
}

/// A tool item's output, as text.
fn call_output(item: &Value) -> String {
    match item["type"].as_str() {
        Some("commandExecution") => item["aggregatedOutput"].as_str().unwrap_or_default().to_string(),
        Some("fileChange") => item["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["path"].as_str().map(|p| format!("edited {p}")))
            .collect::<Vec<_>>()
            .join("\n"),
        Some("mcpToolCall") => {
            if let Some(e) = item["error"]["message"].as_str() {
                return e.to_string();
            }
            item["result"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => String::new(),
    }
}

/// `session/update` bodies for a tool item starting (`tool_call`).
pub fn tool_started(item: &Value) -> Option<Value> {
    let mut u = call_fields(item)?;
    u["sessionUpdate"] = json!("tool_call");
    u["status"] = json!("in_progress");
    Some(u)
}

/// `session/update` body for a tool item finishing (`tool_call_update`).
pub fn tool_finished(item: &Value) -> Option<Value> {
    let mut u = call_fields(item)?;
    u["sessionUpdate"] = json!("tool_call_update");
    u["status"] = json!(status(&item["status"]));
    u["content"] = text_content(&call_output(item));
    Some(u)
}

/// Codex's plan as ACP's.
pub fn plan(params: &Value) -> Value {
    let entries: Vec<Value> = params["plan"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            json!({"content": s["step"], "priority": "medium", "status": match s["status"].as_str() {
                Some("completed") => "completed",
                Some("inProgress") => "in_progress",
                _ => "pending",
            }})
        })
        .collect();
    json!({"sessionUpdate": "plan", "entries": entries})
}

/// The answers an approval offers, as ACP permission options (ids are
/// Codex's decisions).
pub fn approval_options() -> Value {
    json!([
        {"optionId": "accept", "name": "Allow", "kind": "allow_once"},
        {"optionId": "acceptForSession", "name": "Allow for this session", "kind": "allow_always"},
        {"optionId": "decline", "name": "Deny", "kind": "reject_once"},
    ])
}

/// The tool call an approval request is about, for `session/request_permission`.
/// `known` is the item as `item/started` showed it.
pub fn approval_call(method: &str, params: &Value, known: Option<&Value>) -> Value {
    let id = params["itemId"].clone();
    let mut call = known
        .and_then(call_fields)
        .unwrap_or_else(|| json!({"toolCallId": id, "kind": "other", "title": "a tool"}));
    if method == "item/commandExecution/requestApproval" {
        call["kind"] = json!("execute");
        if let Some(c) = params["command"].as_str() {
            call["title"] = json!(c);
            call["rawInput"] = json!({"command": c, "cwd": params["cwd"]});
        }
    } else if method == "item/fileChange/requestApproval" {
        call["kind"] = json!("edit");
    }
    if let Some(r) = params["reason"].as_str().filter(|r| !r.is_empty()) {
        call["rawInput"]["reason"] = json!(r);
    }
    call["toolCallId"] = id;
    call["status"] = json!("pending");
    call
}

/// Codex's decision for the person's answer to a permission request.
pub fn decision(outcome: &Value) -> &'static str {
    match outcome["outcome"]["optionId"].as_str() {
        _ if outcome["outcome"]["outcome"] != "selected" => "cancel",
        Some("accept") => "accept",
        Some("acceptForSession") => "acceptForSession",
        _ => "decline",
    }
}

/// A loaded thread's turns as ACP history updates.
pub fn replay(thread: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for turn in thread["turns"].as_array().into_iter().flatten() {
        // Messages in a row would run together: a blank line between them.
        let mut said = false;
        for item in turn["items"].as_array().into_iter().flatten() {
            match item["type"].as_str() {
                Some("userMessage") => {
                    let text: Vec<&str> = item["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| c["text"].as_str())
                        .collect();
                    if !text.is_empty() {
                        out.push(json!({"sessionUpdate": "user_message_chunk",
                            "content": {"type": "text", "text": text.join("\n")}}));
                    }
                }
                Some("agentMessage") => {
                    if let Some(t) = item["text"].as_str().filter(|t| !t.is_empty()) {
                        let text = if said { format!("\n\n{t}") } else { t.to_string() };
                        said = true;
                        out.push(json!({"sessionUpdate": "agent_message_chunk",
                            "content": {"type": "text", "text": text}}));
                    }
                }
                _ => {
                    if let (Some(a), Some(b)) = (tool_started(item), tool_finished(item)) {
                        said = false;
                        out.push(a);
                        out.push(b);
                    }
                }
            }
        }
    }
    out
}

type Reply = std::result::Result<Value, String>;

#[derive(Default)]
struct Thread {
    /// The ACP `session/prompt` request waiting for this turn to end.
    prompt: Option<Value>,
    turn: Option<String>,
    error: Option<String>,
    cancelled: bool,
    /// Agent messages that streamed deltas, and whether any text was sent
    /// this turn (to separate one message from the next).
    streamed: HashSet<String>,
    said: bool,
    current_msg: Option<String>,
    /// Tool items as `item/started` showed them (approvals name them).
    items: HashMap<String, Value>,
}

struct Bridge {
    acp_out: Mutex<std::io::Stdout>,
    codex_in: Mutex<ChildStdin>,
    next: Mutex<u64>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    threads: Mutex<HashMap<String, Thread>>,
    /// Our ACP permission requests: our id → Codex's request id.
    asked: Mutex<HashMap<u64, Value>>,
    policy: Policy,
}

impl Bridge {
    fn to_client(&self, m: Value) {
        let mut out = self.acp_out.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(out, "{m}").and_then(|_| out.flush());
    }

    fn to_codex(&self, m: Value) -> Result<()> {
        let mut w = self.codex_in.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(w, "{m}")?;
        w.flush()?;
        Ok(())
    }

    fn id(&self) -> u64 {
        let mut n = self.next.lock().unwrap_or_else(|e| e.into_inner());
        *n += 1;
        *n
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.id();
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        self.to_codex(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        match rx.recv_timeout(Duration::from_secs(300)) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(anyhow!(e)),
            Err(_) => Err(anyhow!("Codex did not answer {method}")),
        }
    }

    fn update(&self, session: &str, update: Value) {
        self.to_client(json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": session, "update": update}}));
    }

    fn respond(&self, id: &Value, result: Value) {
        self.to_client(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn respond_error(&self, id: &Value, message: &str) {
        self.to_client(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": message}}));
    }

    fn threads(&self) -> std::sync::MutexGuard<'_, HashMap<String, Thread>> {
        self.threads.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn session_params(&self, p: &Value) -> Value {
        let mut t = self.policy.thread_params();
        if let Some(cwd) = p["cwd"].as_str() {
            t["cwd"] = json!(cwd);
        }
        let mcp = mcp_config(&p["mcpServers"]);
        if mcp.as_object().is_some_and(|m| !m.is_empty()) {
            t["config"] = json!({"mcp_servers": mcp});
        }
        t
    }

    /// A request or notification from Commonshell (the ACP client).
    fn from_client(self: &Arc<Self>, m: Value) {
        let id = m.get("id").cloned();
        let method = m["method"].as_str().unwrap_or_default().to_string();
        let p = m["params"].clone();
        // An answer to one of our permission requests.
        if method.is_empty() {
            let ours = id.as_ref().and_then(Value::as_u64);
            let codex_id = ours.and_then(|n| self.asked.lock().unwrap_or_else(|e| e.into_inner()).remove(&n));
            if let Some(codex_id) = codex_id {
                let d = decision(&m["result"]);
                let _ = self.to_codex(json!({"jsonrpc": "2.0", "id": codex_id, "result": {"decision": d}}));
            }
            return;
        }
        let Some(id) = id else {
            if method == "session/cancel"
                && let Some(s) = p["sessionId"].as_str()
            {
                let turn = {
                    let mut t = self.threads();
                    let th = t.entry(s.to_string()).or_default();
                    th.cancelled = true;
                    th.turn.clone()
                };
                if let Some(turn) = turn {
                    let me = self.clone();
                    let s = s.to_string();
                    std::thread::spawn(move || {
                        let _ = me.call("turn/interrupt", json!({"threadId": s, "turnId": turn}));
                    });
                }
            }
            return;
        };
        let me = self.clone();
        // Each request on its own thread: a prompt waits for its turn to end
        // while permission answers keep arriving.
        std::thread::spawn(move || {
            let r = match method.as_str() {
                "initialize" => Ok(json!({
                    "protocolVersion": crate::acp::PROTOCOL_VERSION,
                    "agentCapabilities": {"loadSession": true,
                        "promptCapabilities": {"image": false, "audio": false, "embeddedContext": true}},
                    "authMethods": [],
                    "agentInfo": {"name": "codex (via Commonshell)", "version": env!("CARGO_PKG_VERSION")},
                })),
                "session/new" => me.call("thread/start", me.session_params(&p)).and_then(|r| {
                    let tid = r["thread"]["id"].as_str().context("Codex gave no thread id")?.to_string();
                    me.threads().insert(tid.clone(), Thread::default());
                    Ok(json!({"sessionId": tid}))
                }),
                "session/load" => {
                    let sid = p["sessionId"].as_str().unwrap_or_default().to_string();
                    let mut params = me.session_params(&p);
                    params["threadId"] = json!(sid);
                    me.call("thread/resume", params).map(|r| {
                        me.threads().insert(sid.clone(), Thread::default());
                        for u in replay(&r["thread"]) {
                            me.update(&sid, u);
                        }
                        json!({})
                    })
                }
                "session/prompt" => {
                    let sid = p["sessionId"].as_str().unwrap_or_default().to_string();
                    {
                        let mut t = me.threads();
                        let th = t.entry(sid.clone()).or_default();
                        th.prompt = Some(id.clone());
                        th.error = None;
                        th.cancelled = false;
                        th.said = false;
                    }
                    match me.call("turn/start", json!({"threadId": sid, "input": input(&p["prompt"])})) {
                        Ok(r) => {
                            if let Some(turn) = r["turn"]["id"].as_str() {
                                me.threads().entry(sid).or_default().turn = Some(turn.to_string());
                            }
                            return; // answered on turn/completed
                        }
                        Err(e) => {
                            me.threads().entry(sid).or_default().prompt = None;
                            Err(e)
                        }
                    }
                }
                "session/set_mode" | "session/set_model" => Ok(json!({})),
                other => Err(anyhow!("method not supported: {other}")),
            };
            match r {
                Ok(v) => me.respond(&id, v),
                Err(e) => me.respond_error(&id, &format!("{e:#}")),
            }
        });
    }

    /// A message from Codex's app server.
    fn from_codex(&self, m: Value) {
        let method = m["method"].as_str();
        match (m.get("id"), method) {
            // A reply to one of our calls.
            (Some(id), None) => {
                let tx = id.as_u64().and_then(|n| self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&n));
                if let Some(tx) = tx {
                    let reply = match m.get("error") {
                        Some(e) => Err(e["message"].as_str().map(String::from).unwrap_or_else(|| e.to_string())),
                        None => Ok(m["result"].clone()),
                    };
                    let _ = tx.send(reply);
                }
            }
            // Codex asks us something.
            (Some(id), Some(method)) => self.codex_request(id.clone(), method, &m["params"]),
            (None, Some(method)) => self.codex_notification(method, &m["params"]),
            _ => {}
        }
    }

    fn codex_request(&self, id: Value, method: &str, p: &Value) {
        let reply = |result: Value| {
            let _ = self.to_codex(json!({"jsonrpc": "2.0", "id": id, "result": result}));
        };
        match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                let sid = p["threadId"].as_str().unwrap_or_default().to_string();
                let known = p["itemId"]
                    .as_str()
                    .and_then(|i| self.threads().get(&sid).and_then(|t| t.items.get(i).cloned()));
                let ours = self.id();
                self.asked.lock().unwrap_or_else(|e| e.into_inner()).insert(ours, id.clone());
                self.to_client(json!({"jsonrpc": "2.0", "id": ours, "method": "session/request_permission",
                    "params": {"sessionId": sid, "toolCall": approval_call(method, p, known.as_ref()),
                        "options": approval_options()}}));
            }
            "mcpServer/elicitation/request" => reply(json!({"action": "decline"})),
            _ => {
                let _ = self.to_codex(json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32601, "message": format!("Commonshell does not handle {method}")}}));
            }
        }
    }

    fn codex_notification(&self, method: &str, p: &Value) {
        let sid = p["threadId"].as_str().unwrap_or_default().to_string();
        match method {
            "item/agentMessage/delta" => {
                let item = p["itemId"].as_str().unwrap_or_default().to_string();
                let gap = {
                    let mut t = self.threads();
                    let th = t.entry(sid.clone()).or_default();
                    let new = th.current_msg.as_deref() != Some(&item);
                    let gap = new && th.said;
                    th.current_msg = Some(item.clone());
                    th.streamed.insert(item);
                    th.said = true;
                    gap
                };
                let text = p["delta"].as_str().unwrap_or_default();
                let text = if gap { format!("\n\n{text}") } else { text.to_string() };
                self.update(&sid, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}));
            }
            "item/started" => {
                let item = &p["item"];
                if let Some(u) = tool_started(item) {
                    if let Some(i) = item["id"].as_str() {
                        self.threads().entry(sid.clone()).or_default().items.insert(i.to_string(), item.clone());
                    }
                    self.update(&sid, u);
                }
            }
            "item/completed" => {
                let item = &p["item"];
                if item["type"] == "agentMessage" {
                    let id = item["id"].as_str().unwrap_or_default().to_string();
                    let text = item["text"].as_str().unwrap_or_default();
                    let gap = {
                        let mut t = self.threads();
                        let th = t.entry(sid.clone()).or_default();
                        if th.streamed.remove(&id) || text.is_empty() {
                            None
                        } else {
                            let gap = th.said;
                            th.said = true;
                            th.current_msg = Some(id);
                            Some(gap)
                        }
                    };
                    if let Some(gap) = gap {
                        let text = if gap { format!("\n\n{text}") } else { text.to_string() };
                        self.update(&sid, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}));
                    }
                } else if let Some(u) = tool_finished(item) {
                    if let Some(i) = item["id"].as_str() {
                        self.threads().entry(sid.clone()).or_default().items.remove(i);
                    }
                    self.update(&sid, u);
                }
            }
            "turn/plan/updated" => self.update(&sid, plan(p)),
            "error" => {
                if let Some(e) = p["error"]["message"].as_str() {
                    self.threads().entry(sid).or_default().error = Some(e.to_string());
                }
            }
            "turn/completed" => {
                let (prompt, error, cancelled) = {
                    let mut t = self.threads();
                    let th = t.entry(sid).or_default();
                    th.turn = None;
                    th.current_msg = None;
                    (th.prompt.take(), th.error.take(), th.cancelled)
                };
                let Some(prompt) = prompt else { return };
                let turn = &p["turn"];
                match turn["status"].as_str() {
                    Some("failed") => {
                        let msg = turn["error"]["message"].as_str().map(String::from).or(error);
                        self.respond_error(&prompt, &msg.unwrap_or_else(|| "Codex stopped with an error".into()));
                    }
                    Some("interrupted") => self.respond(&prompt, json!({"stopReason": "cancelled"})),
                    _ if cancelled => self.respond(&prompt, json!({"stopReason": "cancelled"})),
                    _ => self.respond(&prompt, json!({"stopReason": "end_turn"})),
                }
            }
            _ => {}
        }
    }
}

/// Run the bridge: ACP on this process's stdin/stdout, `codex app-server`
/// behind it, given `config` as its `-c` overrides. Returns when either side
/// closes.
pub fn serve(codex: &Path, policy: Policy, config: &[String]) -> Result<()> {
    let mut child = Command::new(codex)
        .arg("app-server")
        .args(config.iter().flat_map(|kv| ["-c", kv.as_str()]))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("starting {} app-server", codex.display()))?;
    let codex_in = child.stdin.take().context("no stdin")?;
    let codex_out = child.stdout.take().context("no stdout")?;
    let bridge = Arc::new(Bridge {
        acp_out: Mutex::new(std::io::stdout()),
        codex_in: Mutex::new(codex_in),
        next: Mutex::new(0),
        pending: Mutex::new(HashMap::new()),
        threads: Mutex::new(HashMap::new()),
        asked: Mutex::new(HashMap::new()),
        policy,
    });
    {
        let b = bridge.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(codex_out).lines().map_while(Result::ok) {
                if let Ok(m) = serde_json::from_str::<Value>(&line) {
                    b.from_codex(m);
                }
            }
            // Codex exited: so does the bridge, and Commonshell sees it close.
            std::process::exit(0);
        });
    }
    bridge
        .call("initialize", json!({"clientInfo": {"name": "commonshell", "version": env!("CARGO_PKG_VERSION")}}))
        .context("Codex app server did not start")?;
    bridge.to_codex(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))?;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Ok(m) = serde_json::from_str::<Value>(&line) {
            bridge.from_client(m);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs() -> McpServer {
        McpServer { name: "commonshell".into(), command: "/Apps/Common shell/cs".into(), args: vec!["mcp".into()] }
    }

    #[test]
    fn toml_strings_escape() {
        assert_eq!(toml_str("a \"b\"\\\nc"), r#""a \"b\"\\\nc""#);
        assert_eq!(toml_str("\u{1}"), r#""\u0001""#);
    }

    #[test]
    fn agent_args_add_server_note_and_hooks() {
        let a = agent_args("Be kind.", &[cs()]);
        assert!(a.chunks(2).all(|p| p[0] == "-c"));
        assert!(a.contains(&r#"mcp_servers.commonshell={command="/Apps/Common shell/cs",args=["mcp"],env={CS_AGENT_ENGINE="codex"}}"#.to_string()));
        assert!(a.contains(&r#"developer_instructions="Be kind.""#.to_string()));
        assert!(a.iter().any(|x| x.starts_with("hooks.SessionStart=") && x.contains(r"'/Apps/Common shell/cs' memory hook session-start --plain")));
        assert!(a.iter().any(|x| x.starts_with("hooks.UserPromptSubmit=") && x.contains("memory hook prompt --plain")));
        assert!(agent_args("", &[]).is_empty());
        // Without Commonshell's own server there is nothing to run hooks with.
        let other = McpServer { name: "x".into(), command: "x".into(), args: vec![] };
        assert!(!agent_args("", &[other]).iter().any(|x| x.starts_with("hooks.")));
    }

    #[test]
    fn yolo_and_resume_respect_the_persons_flags() {
        let a = vec!["--model".to_string(), "m".to_string()];
        assert_eq!(with_yolo(&a, true).last().unwrap(), "--dangerously-bypass-approvals-and-sandbox");
        assert_eq!(with_yolo(&a, false), a);
        let asked = vec!["-a".to_string(), "never".to_string()];
        assert_eq!(with_yolo(&asked, true), asked);
        assert_eq!(with_resume(&a, Some("t1"))[..2], ["resume".to_string(), "t1".to_string()]);
        assert_eq!(with_resume(&a, None), a);
    }

    #[test]
    fn acp_servers_and_prompts_become_codex_shapes() {
        let s = json!([{"name": "commonshell", "command": "/cs", "args": ["mcp"], "env": [{"name": "CS_AGENT_ENGINE", "value": "codex"}]}]);
        assert_eq!(mcp_config(&s), json!({"commonshell": {"command": "/cs", "args": ["mcp"], "env": {"CS_AGENT_ENGINE": "codex"}}}));
        let p = json!([{"type": "text", "text": "note"}, {"type": "image", "data": "x"}, {"type": "text", "text": "hi"}]);
        assert_eq!(input(&p), vec![json!({"type": "text", "text": "note"}), json!({"type": "text", "text": "hi"})]);
    }

    #[test]
    fn tool_items_map_to_acp_calls() {
        let cmd = json!({"type": "commandExecution", "id": "e1", "command": "/bin/zsh -lc ls", "cwd": "/p", "status": "inProgress"});
        let u = tool_started(&cmd).unwrap();
        assert_eq!((u["sessionUpdate"].as_str(), u["kind"].as_str(), u["status"].as_str()), (Some("tool_call"), Some("execute"), Some("in_progress")));
        assert_eq!(u["rawInput"]["command"], "/bin/zsh -lc ls");
        let done = json!({"type": "commandExecution", "id": "e1", "command": "ls", "status": "completed", "aggregatedOutput": "a\nb"});
        let u = tool_finished(&done).unwrap();
        assert_eq!(u["status"], "completed");
        assert_eq!(u["content"][0]["content"]["text"], "a\nb");
        let edit = json!({"type": "fileChange", "id": "f1", "status": "declined", "changes": [{"path": "/p/a.rs", "diff": "", "kind": {"type": "add"}}]});
        let u = tool_finished(&edit).unwrap();
        assert_eq!((u["kind"].as_str(), u["status"].as_str(), u["title"].as_str()), (Some("edit"), Some("failed"), Some("Edit /p/a.rs")));
        assert_eq!(u["rawInput"]["path"], "/p/a.rs");
        assert!(tool_started(&json!({"type": "reasoning", "id": "r"})).is_none());
    }

    #[test]
    fn approvals_round_trip() {
        let p = json!({"itemId": "e1", "threadId": "t", "command": "rm x", "cwd": "/p", "reason": "needs write"});
        let c = approval_call("item/commandExecution/requestApproval", &p, None);
        assert_eq!((c["toolCallId"].as_str(), c["kind"].as_str(), c["title"].as_str()), (Some("e1"), Some("execute"), Some("rm x")));
        assert_eq!(c["rawInput"]["reason"], "needs write");
        let known = json!({"type": "fileChange", "id": "f1", "changes": [{"path": "/p/a"}]});
        let c = approval_call("item/fileChange/requestApproval", &json!({"itemId": "f1"}), Some(&known));
        assert_eq!((c["kind"].as_str(), c["rawInput"]["path"].as_str()), (Some("edit"), Some("/p/a")));
        // Commonshell's own answers, through acp::permission_outcome.
        use crate::chat::Decision;
        let opts = approval_options().as_array().unwrap().clone();
        let pick = |d| decision(&json!({"outcome": crate::acp::permission_outcome(d, &opts)["outcome"]}));
        assert_eq!(pick(Some(Decision::Allow)), "accept");
        assert_eq!(pick(Some(Decision::AllowSession)), "acceptForSession");
        assert_eq!(pick(Some(Decision::Deny)), "decline");
        assert_eq!(pick(None), "cancel");
    }

    #[test]
    fn plans_and_history_replay() {
        let p = plan(&json!({"plan": [{"step": "a", "status": "completed"}, {"step": "b", "status": "inProgress"}]}));
        assert_eq!(p["entries"][1], json!({"content": "b", "priority": "medium", "status": "in_progress"}));
        let thread = json!({"turns": [{"items": [
            {"type": "userMessage", "id": "u", "content": [{"type": "text", "text": "hi"}]},
            {"type": "commandExecution", "id": "e", "command": "ls", "status": "completed", "aggregatedOutput": ""},
            {"type": "agentMessage", "id": "m", "text": "done"},
        ]}]});
        let kinds: Vec<_> = replay(&thread).iter().map(|u| u["sessionUpdate"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["user_message_chunk", "tool_call", "tool_call_update", "agent_message_chunk"]);
    }

    /// With the real Codex (`codex` on PATH, a working model in
    /// CS_CODEX_TEST_MODEL): the hooks `agent_args` adds are trusted by
    /// `trust_args` and their output reaches the model.
    /// `CS_CODEX_TEST_MODEL=<model> cargo test -p cs-session --lib codex -- --ignored`
    #[test]
    #[ignore]
    fn real_codex_runs_the_trusted_hooks() {
        let model = std::env::var("CS_CODEX_TEST_MODEL").expect("CS_CODEX_TEST_MODEL");
        let codex = crate::engines::resolve("codex", crate::spawn::login_path()).expect("codex");
        let dir = std::env::temp_dir().join(format!("cs-codex-hooks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-cs");
        std::fs::write(&fake, "#!/bin/sh\ncat >/dev/null\n[ \"$3\" = session-start ] && echo 'Project codename: PELICAN.'\nexit 0\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let server = McpServer { name: "commonshell".into(), command: fake.display().to_string(), args: vec!["mcp".into()] };
        let flags = trust_args(&codex, &agent_args("Answer in one word.", &[server]), &dir);
        assert!(flags.iter().any(|f| f.starts_with("hooks.state=")), "{flags:?}");
        let out = Command::new(&codex)
            .args(["exec", "--skip-git-repo-check", "-m", &model])
            .args(&flags)
            .arg("What is the project codename from your context?")
            .current_dir(&dir)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("PELICAN"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
