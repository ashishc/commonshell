//! Agent Client Protocol (ACP): drive any coding agent that speaks it (Antigravity
//! CLI, OpenCode, Kiro CLI, Codex and Claude through adapters, …) the way
//! chat mode drives Claude. JSON-RPC 2.0, one message per line on the agent's
//! stdin/stdout.
//!
//! - [`Conn`] is the connection: requests with replies, notifications, and
//!   the agent's own requests to us (permissions, file reads and writes),
//!   answered later by whoever handles them.
//! - [`update_items`] and [`permission_item`] turn the agent's messages into
//!   the same [`ChatItem`]s Claude's stream produces, so the chat view, the
//!   phone and permission cards work unchanged.
//!
//! Spec: <https://agentclientprotocol.com/protocol/v1/draft/schema>.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::chat::{ChatItem, Decision};

pub const PROTOCOL_VERSION: u64 = 1;

/// Something the agent sent us.
#[derive(Debug, Clone)]
pub enum Incoming {
    /// No reply expected (`session/update`).
    Notification { method: String, params: Value },
    /// Needs a reply with [`Conn::respond`] or [`Conn::respond_error`].
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// The agent's stdout closed: it exited. Carries its exit code and the
    /// end of its stderr.
    Closed { code: Option<i32>, stderr: String },
}

pub type Handler = Arc<dyn Fn(&Arc<Conn>, Incoming) + Send + Sync>;

type Reply = std::result::Result<Value, String>;

pub struct Conn {
    stdin: Mutex<ChildStdin>,
    child: Arc<Mutex<Child>>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
}

impl std::fmt::Debug for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conn").finish_non_exhaustive()
    }
}

/// stderr kept to explain why an agent died.
const STDERR_TAIL: usize = 4 * 1024;

impl Conn {
    /// Start the agent (`argv`) in `cwd` and read its messages on a thread;
    /// everything it sends that isn't a reply goes to `handler`.
    pub fn spawn(
        argv: &[String],
        cwd: &std::path::Path,
        path_env: &std::ffi::OsStr,
        handler: Handler,
    ) -> Result<Arc<Self>> {
        let (bin, args) = argv.split_first().context("the agent has no command")?;
        let mut command = Command::new(bin);
        crate::spawn::no_window(&mut command);
        for var in crate::spawn::PARENT_SESSION_VARS {
            command.env_remove(var);
        }
        let mut child = command
            .args(args)
            .current_dir(cwd)
            .env("PATH", path_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("running {bin}"))?;
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;
        let stdin = child.stdin.take().context("no stdin")?;
        let conn = Arc::new(Self {
            stdin: Mutex::new(stdin),
            child: Arc::new(Mutex::new(child)),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
        });

        let tail = Arc::new(Mutex::new(String::new()));
        {
            let tail = tail.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut t = tail.lock().unwrap_or_else(|e| e.into_inner());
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
        {
            let conn = conn.clone();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        continue; // not JSON-RPC (an agent's stray output)
                    };
                    conn.dispatch(msg, &handler);
                }
                // Closed: fail whatever waits on a reply, then report the exit.
                for (_, tx) in conn
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .drain()
                {
                    let _ = tx.send(Err("the agent exited".into()));
                }
                let code = conn
                    .child
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .wait()
                    .ok()
                    .and_then(|s| s.code());
                thread::sleep(Duration::from_millis(50)); // let stderr drain
                let stderr = tail
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .trim()
                    .to_string();
                handler(&conn, Incoming::Closed { code, stderr });
            });
        }
        Ok(conn)
    }

    fn dispatch(self: &Arc<Self>, msg: Value, handler: &Handler) {
        let method = msg.get("method").and_then(Value::as_str).map(String::from);
        let id = msg.get("id").cloned().filter(|i| !i.is_null());
        match (method, id) {
            (Some(method), Some(id)) => handler(
                self,
                Incoming::Request {
                    id,
                    method,
                    params: msg.get("params").cloned().unwrap_or(Value::Null),
                },
            ),
            (Some(method), None) => handler(
                self,
                Incoming::Notification {
                    method,
                    params: msg.get("params").cloned().unwrap_or(Value::Null),
                },
            ),
            (None, Some(id)) => {
                let Some(n) = id.as_u64() else { return };
                let Some(tx) = self
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&n)
                else {
                    return;
                };
                let reply = match msg.get("error") {
                    Some(e) => Err(e
                        .get("message")
                        .and_then(Value::as_str)
                        .map_or_else(|| e.to_string(), String::from)),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.send(reply);
            }
            (None, None) => {}
        }
    }

    fn write(&self, msg: &Value) -> Result<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(stdin, "{msg}")
            .and_then(|_| stdin.flush())
            .context("the agent is not reading input")
    }

    fn send_request(&self, method: &str, params: Value) -> Result<mpsc::Receiver<Reply>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        Ok(rx)
    }

    /// Ask and wait for the reply (at most `timeout`).
    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let rx = self.send_request(method, params)?;
        match rx.recv_timeout(timeout) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(anyhow!("{method}: {e}")),
            Err(_) => bail!("{method}: no answer from the agent"),
        }
    }

    /// Ask, and call `done` with the reply on another thread (a prompt turn
    /// can run for a long time).
    pub fn request_then(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(Reply) + Send + 'static,
    ) -> Result<()> {
        let rx = self.send_request(method, params)?;
        thread::spawn(move || done(rx.recv().unwrap_or_else(|_| Err("the agent exited".into()))));
        Ok(())
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    pub fn respond(&self, id: &Value, result: Value) -> Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    pub fn respond_error(&self, id: &Value, code: i64, message: &str) -> Result<()> {
        self.write(
            &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        )
    }

    /// Stop the agent and everything it started, and wait (briefly) until
    /// they are gone. Wrappers such as `aim sandbox` run the real agent as a
    /// grandchild (Kiro's node engine even in its own process group); killing
    /// only the direct child left those running, and Kiro's engine kept its
    /// session lock, so `kiro-cli chat --resume-id` refused the conversation
    /// ("This session is loaded in another program") after a chat → terminal
    /// switch.
    pub fn kill(&self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(unix)]
        stop_tree(&mut child);
        let _ = child.kill();
        let _ = child.try_wait();
    }
}

/// SIGTERM `child` and its descendants (found before any of them dies, as
/// orphans are re-parented), give them up to 3 s to exit and release what
/// they hold, then SIGKILL whatever is left.
#[cfg(unix)]
fn stop_tree(child: &mut Child) {
    stop_process_tree(child.id(), || matches!(child.try_wait(), Ok(Some(_))));
}

/// [`stop_tree`] for a process we know only by pid (a terminal tab's
/// program); `root_done` says whether the root itself has exited (a child of
/// ours stays a zombie until reaped, so the caller knows best).
#[cfg(unix)]
pub(crate) fn stop_process_tree(root: u32, mut root_done: impl FnMut() -> bool) {
    let root = root as libc::pid_t;
    let pids = descendants(root);
    let signal = |pids: &[libc::pid_t], sig| {
        for &p in pids {
            // SAFETY: plain kill(2) on pids we just listed.
            unsafe { libc::kill(p, sig) };
        }
    };
    signal(&[root], libc::SIGTERM);
    signal(&pids, libc::SIGTERM);
    let alive = |p: libc::pid_t| unsafe { libc::kill(p, 0) } == 0;
    for _ in 0..30 {
        if root_done() && !pids.iter().any(|&p| alive(p)) {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    signal(&pids, libc::SIGKILL);
}

/// Every process below `root`, from one `ps` listing.
#[cfg(unix)]
fn descendants(root: libc::pid_t) -> Vec<libc::pid_t> {
    let Ok(out) = Command::new("/bin/ps").args(["-axo", "pid=,ppid="]).output() else {
        return Vec::new();
    };
    let pairs: Vec<(libc::pid_t, libc::pid_t)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace().map(str::parse);
            Some((it.next()?.ok()?, it.next()?.ok()?))
        })
        .collect();
    let mut found = vec![root];
    let mut i = 0;
    while i < found.len() {
        let parent = found[i];
        found.extend(pairs.iter().filter(|&&(_, pp)| pp == parent).map(|&(p, _)| p));
        i += 1;
    }
    found.remove(0);
    found
}

/// What the client offers the agent in `initialize`: files go through us,
/// so every read and write is seen (and, later, graded); commands stay with
/// the agent for now.
pub fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": {"fs": {"readTextFile": true, "writeTextFile": true}, "terminal": false},
        "clientInfo": {"name": "commonshell", "version": env!("CARGO_PKG_VERSION")},
    })
}

/// An MCP server to hand the agent with every session (stdio form).
#[derive(Debug, Clone, PartialEq)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

/// The servers as `session/new` takes them. Each knows which agent it
/// serves (`CS_AGENT_ENGINE`), so learnings record where they came from.
pub fn mcp_servers_json(servers: &[McpServer], engine: &str) -> Value {
    servers
        .iter()
        .map(|s| {
            json!({"name": s.name, "command": s.command, "args": s.args,
                "env": [{"name": "CS_AGENT_ENGINE", "value": engine}]})
        })
        .collect()
}

/// The text of a content block, or a short stand-in for other kinds.
fn content_text(c: &Value) -> Option<String> {
    match c["type"].as_str() {
        Some("text") => c["text"].as_str().map(String::from),
        Some("resource_link") => c["uri"].as_str().map(|u| format!("[{u}]")),
        Some("resource") => c["resource"]["text"].as_str().map(String::from),
        Some("image") => Some("[image]".into()),
        _ => None,
    }
}

/// A tool call's output as text: its content blocks, diffs as "edited <path>".
fn tool_output(content: &Value) -> String {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c["type"].as_str() {
            Some("content") => content_text(&c["content"]),
            Some("diff") => c["path"]
                .as_str()
                .map(|p| format!("edited {}", p.strip_prefix("file://").unwrap_or(p))),
            Some("terminal") => Some("[terminal]".into()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The tool-use item for a new tool call: its title as the name, and its
/// input with the ACP `kind` and `locations` alongside.
fn tool_use(u: &Value) -> ChatItem {
    let mut input = u["rawInput"].clone();
    if !input.is_object() {
        input = json!({});
    }
    if let Some(kind) = u["kind"].as_str() {
        input["_kind"] = json!(kind);
    }
    if let Some(locs) = u["locations"].as_array().filter(|l| !l.is_empty()) {
        input["_locations"] = json!(locs);
    }
    ChatItem::ToolUse {
        id: u["toolCallId"].as_str().unwrap_or_default().to_string(),
        name: u["title"]
            .as_str()
            .or(u["kind"].as_str())
            .unwrap_or("tool")
            .to_string(),
        input,
    }
}

/// The tool call a `session/update` is about, if any.
pub fn call_id(params: &Value) -> Option<&str> {
    params["update"]["toolCallId"].as_str()
}

/// The tool-use item for an update about a call not seen yet: some agents
/// (Kiro) skip `tool_call` and start with `tool_call_update`.
pub fn first_update(params: &Value) -> Option<ChatItem> {
    let u = &params["update"];
    (u["sessionUpdate"] == "tool_call_update").then(|| tool_use(u))
}

/// Fill in a tool call shown before its input or title were known (later
/// updates carry them). True when `item` changed.
pub fn fill_call(item: &mut ChatItem, params: &Value) -> bool {
    let ChatItem::ToolUse { name, input, .. } = item else {
        return false;
    };
    let u = &params["update"];
    let mut changed = false;
    if let Some(raw) = u["rawInput"].as_object().filter(|r| !r.is_empty())
        && !input
            .as_object()
            .is_some_and(|i| i.keys().any(|k| !k.starts_with('_')))
    {
        for (k, v) in raw {
            input[k] = v.clone();
        }
        changed = true;
    }
    if name == "tool"
        && let Some(t) = u["title"].as_str().or(u["kind"].as_str())
    {
        *name = t.to_string();
        changed = true;
    }
    changed
}

/// How one `session/update` changes the chat: items to add, or text to add
/// to the reply being streamed.
#[derive(Debug, PartialEq)]
pub enum Change {
    Push(ChatItem),
    /// More of the assistant's reply (stream chunks).
    AppendText(String),
    /// More of a message the person sent (replayed history).
    AppendUser(String),
}

pub fn update_items(params: &Value) -> Vec<Change> {
    let u = &params["update"];
    match u["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => content_text(&u["content"])
            .map(Change::AppendText)
            .into_iter()
            .collect(),
        Some("user_message_chunk") => content_text(&u["content"])
            .map(Change::AppendUser)
            .into_iter()
            .collect(),
        Some("tool_call") => {
            let mut out = vec![Change::Push(tool_use(u))];
            if let Some(done) = tool_result(u) {
                out.push(Change::Push(done));
            }
            out
        }
        Some("tool_call_update") => tool_result(u).map(Change::Push).into_iter().collect(),
        Some("plan") => {
            let steps: Vec<String> = u["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    let mark = match e["status"].as_str() {
                        Some("completed") => "[x]",
                        Some("in_progress") => "[~]",
                        _ => "[ ]",
                    };
                    e["content"].as_str().map(|c| format!("- {mark} {c}"))
                })
                .collect();
            if steps.is_empty() {
                Vec::new()
            } else {
                vec![Change::Push(ChatItem::Text {
                    text: format!("Plan:\n{}", steps.join("\n")),
                })]
            }
        }
        // Thoughts, mode and command lists: not shown.
        _ => Vec::new(),
    }
}

/// A finished tool call's result (`completed` or `failed`).
fn tool_result(u: &Value) -> Option<ChatItem> {
    let status = u["status"].as_str()?;
    if status != "completed" && status != "failed" {
        return None;
    }
    Some(ChatItem::ToolResult {
        tool_use_id: u["toolCallId"].as_str().unwrap_or_default().to_string(),
        content: tool_output(&u["content"]),
        is_error: status == "failed",
    })
}

/// The permission card for a `session/request_permission` request. The
/// JSON-RPC id (as JSON text) is the request id, and the agent's options are
/// kept as the suggestions so the answer can pick one.
///
/// `known` is the input of the tool call already shown, if any: agents like
/// Kiro send only a title with the question, so the card would otherwise not
/// say what is asked, and grading could not judge it.
pub fn permission_item(id: &Value, params: &Value, known: Option<&Value>) -> ChatItem {
    let call = &params["toolCall"];
    let mut input = call["rawInput"].clone();
    if !input.as_object().is_some_and(|i| !i.is_empty()) {
        input = known
            .filter(|k| k.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
    }
    let kiro = &params["_meta"]["kiro"];
    let kind = call["kind"]
        .as_str()
        .or(input["_kind"].as_str())
        .or_else(|| kiro_kind(kiro["toolId"].as_str()))
        .or_else(|| kiro_kind(kiro["consent"]["capability"].as_str()))
        .map(String::from);
    if let Some(kind) = kind {
        input["_kind"] = json!(kind);
    }
    if input["command"].is_null()
        && let Some(c) = kiro["command"].as_str()
    {
        input["command"] = json!(c);
    }
    let named = ["path", "file_path", "_locations"]
        .iter()
        .any(|k| !input[*k].is_null());
    if !named
        && input["_kind"] != "execute"
        && let Some(r) = kiro["consent"]["resource"].as_str()
    {
        let root = kiro["consent"]["workspaceRoot"].as_str().unwrap_or_default();
        input["path"] = json!(std::path::Path::new(root).join(r).display().to_string());
    }
    ChatItem::Permission {
        request_id: id.to_string(),
        tool_use_id: call["toolCallId"].as_str().map(String::from),
        tool_name: call["title"]
            .as_str()
            .or(call["kind"].as_str())
            .unwrap_or("a tool")
            .to_string(),
        description: call["title"].as_str().map(String::from),
        input,
        suggestions: params["options"].as_array().cloned().unwrap_or_default(),
        decision: None,
    }
}

/// Kiro's tool ids and consent capabilities as ACP tool kinds.
fn kiro_kind(tool: Option<&str>) -> Option<&'static str> {
    Some(match tool? {
        "fs_write" | "write" | "str_replace" => "edit",
        "fs_read" | "read" => "read",
        "run_command" | "execute_bash" | "shell" | "execute" => "execute",
        "grep" | "glob" | "code" => "search",
        "web_fetch" | "web_search" | "fetch" => "fetch",
        "delete" | "fs_delete" => "delete",
        _ => return None,
    })
}

/// The reply to a permission request: the agent's option that matches the
/// decision (once-only where there is a choice), or "cancelled".
pub fn permission_outcome(decision: Option<Decision>, options: &[Value]) -> Value {
    let wanted: &[&str] = match decision {
        Some(Decision::Allow) => &["allow_once", "allow_always"],
        Some(Decision::AllowSession) => &["allow_always", "allow_once"],
        Some(Decision::Deny) => &["reject_once", "reject_always"],
        None => &[],
    };
    let chosen = wanted
        .iter()
        .find_map(|k| options.iter().find(|o| o["kind"].as_str() == Some(k)));
    match chosen.and_then(|o| o["optionId"].as_str()) {
        Some(option) => json!({"outcome": {"outcome": "selected", "optionId": option}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// `fs/read_text_file`: the file's text, from 1-based `line` for `limit` lines.
pub fn read_text_file(params: &Value) -> Result<Value> {
    let path = params["path"].as_str().context("no path")?;
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    let start = params["line"].as_u64().unwrap_or(1).max(1) as usize - 1;
    let content = match params["limit"].as_u64() {
        None if start == 0 => text,
        limit => text
            .lines()
            .skip(start)
            .take(limit.map_or(usize::MAX, |l| l as usize))
            .collect::<Vec<_>>()
            .join("\n"),
    };
    Ok(json!({"content": content}))
}

/// `fs/write_text_file`: write (creating folders). Returns the path written.
pub fn write_text_file(params: &Value) -> Result<String> {
    let path = params["path"].as_str().context("no path")?;
    let content = params["content"].as_str().context("no content")?;
    if let Some(dir) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {path}"))?;
    Ok(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_map_to_chat_items() {
        let chunk = json!({"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi"}}});
        assert_eq!(update_items(&chunk), [Change::AppendText("Hi".into())]);

        let call = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Edit main.rs",
            "kind": "edit", "status": "pending", "rawInput": {"path": "/x/main.rs"},
            "locations": [{"path": "/x/main.rs"}]}});
        let items = update_items(&call);
        let [Change::Push(ChatItem::ToolUse { id, name, input })] = items.as_slice() else {
            panic!("{items:?}")
        };
        assert_eq!((id.as_str(), name.as_str()), ("t1", "Edit main.rs"));
        assert_eq!(input["_kind"], "edit");
        assert_eq!(input["path"], "/x/main.rs");

        let done = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed",
            "content": [{"type": "content", "content": {"type": "text", "text": "boom"}}, {"type": "diff", "path": "/x/a", "newText": "a"}]}});
        assert_eq!(
            update_items(&done),
            [Change::Push(ChatItem::ToolResult {
                tool_use_id: "t1".into(),
                content: "boom\nedited /x/a".into(),
                is_error: true
            })]
        );
        // In progress: nothing yet.
        let progress = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress"}});
        assert!(update_items(&progress).is_empty());

        let plan = json!({"update": {"sessionUpdate": "plan", "entries": [
            {"content": "Read", "status": "completed"}, {"content": "Fix", "status": "pending"}]}});
        assert_eq!(
            update_items(&plan),
            [Change::Push(ChatItem::Text {
                text: "Plan:\n- [x] Read\n- [ ] Fix".into()
            })]
        );
        assert!(
            update_items(&json!({"update": {"sessionUpdate": "agent_thought_chunk"}})).is_empty()
        );
    }

    #[test]
    fn permissions_pick_the_matching_option() {
        let options = vec![
            json!({"optionId": "a1", "name": "Allow", "kind": "allow_once"}),
            json!({"optionId": "a2", "name": "Always", "kind": "allow_always"}),
            json!({"optionId": "r1", "name": "Reject", "kind": "reject_once"}),
        ];
        let pick = |d| permission_outcome(d, &options)["outcome"]["optionId"].clone();
        assert_eq!(pick(Some(Decision::Allow)), "a1");
        assert_eq!(pick(Some(Decision::AllowSession)), "a2");
        assert_eq!(pick(Some(Decision::Deny)), "r1");
        assert_eq!(
            permission_outcome(None, &options)["outcome"]["outcome"],
            "cancelled"
        );
        // Only "always" offered: a one-off allow still answers with it.
        let only_always = vec![json!({"optionId": "x", "kind": "allow_always"})];
        assert_eq!(
            permission_outcome(Some(Decision::Allow), &only_always)["outcome"]["optionId"],
            "x"
        );
        assert_eq!(
            permission_outcome(Some(Decision::Deny), &only_always)["outcome"]["outcome"],
            "cancelled"
        );

        let item = permission_item(
            &json!(7),
            &json!({"toolCall": {"toolCallId": "t", "title": "Run npm test", "kind": "execute", "rawInput": {"command": "npm test"}}, "options": options}),
            None,
        );
        let ChatItem::Permission {
            request_id,
            tool_name,
            input,
            suggestions,
            ..
        } = item
        else {
            panic!()
        };
        assert_eq!(
            (request_id.as_str(), tool_name.as_str()),
            ("7", "Run npm test")
        );
        assert_eq!(input["_kind"], "execute");
        assert_eq!(suggestions.len(), 3);
    }

    /// Kiro 3.x: no `tool_call`, a title-only permission question, `file://` diffs.
    #[test]
    fn kiro_shaped_calls_and_questions_say_what_they_do() {
        let pending = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "w1", "status": "pending",
            "rawInput": {"path": "/p/hello.txt", "text": "hi"}, "locations": [{"path": "/p/hello.txt"}]}});
        let Some(ChatItem::ToolUse { id, input, .. }) = first_update(&pending) else { panic!() };
        assert_eq!((id.as_str(), input["path"].as_str()), ("w1", Some("/p/hello.txt")));

        // Seen already: the question takes the call's input.
        let ask = json!({"toolCall": {"toolCallId": "w1", "status": "pending", "title": "Write File"},
            "options": [{"optionId": "accept", "kind": "allow_once"}],
            "_meta": {"kiro": {"toolId": "fs_write", "consent": {"capability": "fs_write", "resource": "hello.txt", "workspaceRoot": "/p"}}}});
        let ChatItem::Permission { input, .. } = permission_item(&json!(1), &ask, Some(&input)) else { panic!() };
        assert_eq!((input["_kind"].as_str(), input["path"].as_str()), (Some("edit"), Some("/p/hello.txt")));
        // Not seen: from Kiro's own details.
        let ChatItem::Permission { input, .. } = permission_item(&json!(1), &ask, None) else { panic!() };
        let joined = std::path::Path::new("/p").join("hello.txt").display().to_string(); // `\` on Windows
        assert_eq!((input["_kind"].as_str(), input["path"].as_str()), (Some("edit"), Some(joined.as_str())));
        let run = json!({"toolCall": {"toolCallId": "c1", "title": "ls"},
            "_meta": {"kiro": {"toolId": "run_command", "command": "ls", "consent": {"capability": "shell", "resource": "ls"}}}});
        let ChatItem::Permission { input, .. } = permission_item(&json!(2), &run, None) else { panic!() };
        assert_eq!((input["_kind"].as_str(), input["command"].as_str()), (Some("execute"), Some("ls")));
        assert!(input["path"].is_null());

        // A call shown before its input gets it from a later update.
        let mut shown = first_update(&json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "pending"}})).unwrap();
        let later = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress",
            "title": "List files", "rawInput": {"command": "ls"}}});
        assert!(fill_call(&mut shown, &later));
        assert!(!fill_call(&mut shown, &later), "only once");
        let ChatItem::ToolUse { name, input, .. } = shown else { panic!() };
        assert_eq!((name.as_str(), input["command"].as_str()), ("List files", Some("ls")));

        let done = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "w1", "status": "completed",
            "content": [{"type": "diff", "path": "file:///p/hello.txt", "newText": "hi"}]}});
        assert!(matches!(&update_items(&done)[..], [Change::Push(ChatItem::ToolResult { content, .. })] if content == "edited /p/hello.txt"));
    }

    #[test]
    fn file_reads_honour_line_and_limit() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(&p, "1\n2\n3\n4\n").unwrap();
        let path = p.to_str().unwrap();
        assert_eq!(
            read_text_file(&json!({"path": path})).unwrap()["content"],
            "1\n2\n3\n4\n"
        );
        assert_eq!(
            read_text_file(&json!({"path": path, "line": 2, "limit": 2})).unwrap()["content"],
            "2\n3"
        );
        let w = dir.path().join("new/b.txt");
        write_text_file(&json!({"path": w.to_str().unwrap(), "content": "hi"})).unwrap();
        assert_eq!(std::fs::read_to_string(w).unwrap(), "hi");
    }

    /// A wrapped agent (wrapper → agent in its own process group, as with
    /// `aim sandbox` and Kiro's engine) must go away with the wrapper, or it
    /// keeps the conversation locked.
    #[cfg(unix)]
    #[test]
    fn kill_stops_the_whole_agent_tree() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        let script = format!(
            "perl -e 'setpgrp(0,0); exec \"sleep\", \"300\"' & echo $! > {}; wait",
            pidfile.display()
        );
        let argv = vec!["/bin/sh".to_string(), "-c".to_string(), script];
        let handler: Handler = Arc::new(|_, _| {});
        let conn = Conn::spawn(&argv, dir.path(), &std::env::var_os("PATH").unwrap(), handler)
            .unwrap();
        let mut pid = None;
        for _ in 0..50 {
            if let Some(p) = std::fs::read_to_string(&pidfile).ok().and_then(|s| s.trim().parse().ok()) {
                pid = Some(p);
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let pid: libc::pid_t = pid.expect("the agent started its child");
        thread::sleep(Duration::from_millis(200)); // let it leave the group
        conn.kill();
        let mut gone = false;
        for _ in 0..20 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                gone = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(gone, "grandchild {pid} still running after kill");
    }
}
