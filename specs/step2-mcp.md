# Spec: `cs mcp` — MCP server over stdio

Write `crates/cs-cli/src/mcp.rs`. It implements a Model Context Protocol server
(JSON-RPC 2.0, one JSON message per line on stdin/stdout) so coding agents can
drive Commonshell. Do not use an MCP SDK crate; implement the protocol by hand
with `serde_json::Value`. No new dependencies.

## Available APIs (already exist, do not reimplement)

```rust
// cs_core::store
impl Store {
    pub fn open_in_memory() -> Result<Store>;
    pub fn create_goal(&mut self, title: &str, description: &str) -> Result<Goal>;
    pub fn goal(&self, id: &str) -> Result<Goal>;
    pub fn goals(&self, include_done: bool) -> Result<Vec<Goal>>;
    pub fn task(&self, id: &str) -> Result<Task>;
    pub fn tasks_for_goal(&self, goal_id: &str) -> Result<Vec<Task>>;
    pub fn next_tasks(&self, goal_id: Option<&str>, limit: usize) -> Result<Vec<Task>>;
    pub fn set_task_status(&mut self, id: &str, status: TaskStatus) -> Result<Task>; // errors on Done
    pub fn complete_task(&mut self, id: &str, outcome: Outcome, notes: &str) -> Result<Completion>;
}
pub struct Completion { pub task: Task, pub attempt_number: i64, pub parent_closed: Option<String>, pub goal_closed: bool }

// cs_core::model — Goal, Task are Serialize. TaskStatus and Outcome implement FromStr
// ("todo","in_progress","blocked","done","cancelled" / "pass","fail") and Display.

// cs_core::planner
pub async fn plan_goal(store: &mut Store, router: &Router, patterns: &dyn PatternSource,
                       goal_id: &str, replace: bool) -> Result<PlanResult>;
pub struct PlanResult { pub tasks: Vec<Task>, pub backend: BackendKind, pub model: String,
                        pub escalations: Vec<(BackendKind, String)>, pub patterns_used: usize }
pub struct NoPatterns; // implements PatternSource

// cs_core::llm
impl BackendKind { pub fn as_str(self) -> &'static str } // "local" | "claude"
impl Router { pub fn new(mode: LlmMode, local: Option<Backend>, claude: Option<Backend>) -> Router }
pub enum Backend { Ollama(..), Claude(..), Mock(MockBackend) }
impl MockBackend { pub fn new(replies: impl IntoIterator<Item = Result<Value, String>>) -> Self }
// cs_core::config::LlmMode { Hybrid, Local, Claude }
```

## Public API to write

```rust
pub struct McpServer { store: Store, router: Router }

impl McpServer {
    pub fn new(store: Store, router: Router) -> Self;

    /// Handle one raw line. Returns the response line to write, or None for
    /// notifications and blank lines. Invalid JSON -> JSON-RPC error -32700 with id null.
    pub async fn handle_line(&mut self, line: &str) -> Option<String>;

    /// Handle one parsed message. None for notifications (messages without "id").
    pub async fn handle(&mut self, msg: Value) -> Option<Value>;

    /// Read stdin line by line with tokio (tokio::io::stdin + BufReader::lines),
    /// write each response + "\n" to tokio::io::stdout and flush. Return Ok(()) on EOF.
    /// Never print anything else to stdout.
    pub async fn serve_stdio(mut self) -> Result<()>;
}
```

## Methods

- `initialize`: result `{"protocolVersion": P, "capabilities": {"tools": {"listChanged": false}},
  "serverInfo": {"name": "commonshell", "version": env!("CARGO_PKG_VERSION")},
  "instructions": "<one short paragraph: call get_next_task to find work, complete_task to report results>"}`.
  P = the client's `params.protocolVersion` if it is one of `"2025-06-18"`, `"2025-03-26"`,
  `"2024-11-05"`, otherwise `"2025-06-18"`.
- `ping`: result `{}`.
- `tools/list`: result `{"tools": [...]}`, each tool `{"name", "description", "inputSchema"}`.
- `tools/call`: params `{"name", "arguments"}` (arguments may be missing -> treat as `{}`).
- Any other method with an id: error `{"code": -32601, "message": "method not found: <m>"}`.
- Messages without `"id"` are notifications: do nothing, return None.

## Tools

Every inputSchema is a JSON Schema object with `"additionalProperties": false`.

| name | arguments | result value |
|---|---|---|
| `create_goal` | `title` (string, required), `description` (string), `plan` (boolean, default false) | `{"goal": Goal}` plus, when plan is true, the plan result fields below |
| `plan_goal` | `goal_id` (required), `replace` (boolean, default false) | `{"backend": "local"\|"claude", "model": str, "escalations": [str], "tasks": [Task]}` |
| `list_goals` | `include_done` (boolean, default false) | `{"goals": [{"goal": Goal, "tasks": [Task]}]}` |
| `get_next_task` | `goal_id` (string), `count` (integer 1-20, default 1) | `{"tasks": [Task]}` |
| `get_task` | `task_id` (required) | `{"task": Task}` |
| `set_task_status` | `task_id` (required), `status` (enum: todo, in_progress, blocked, cancelled) | `{"task": Task}` |
| `complete_task` | `task_id` (required), `result` (enum pass, fail; required), `notes` (string) | `{"task": Task, "attempt_number": n, "parent_closed": id or null, "goal_closed": bool, "next": [Task] (up to 1)}` |

Escalation strings are `"<backend>: <error>"`.

Tool call results:
- Success: `{"content": [{"type": "text", "text": <pretty JSON of value>}], "structuredContent": value, "isError": false}`
- Failure from a store/planner error or a missing/invalid argument:
  `{"content": [{"type": "text", "text": <error message>}], "isError": true}` — this is a normal result, not a JSON-RPC error.
- Unknown tool name: JSON-RPC error `{"code": -32602, "message": "unknown tool: <name>"}`.

Use `NoPatterns` for planning for now. `count` above 20 is clamped to 20.

## Tests (in `#[cfg(test)] mod tests`, use `#[tokio::test]`)

Build servers with `Store::open_in_memory()` and
`Router::new(LlmMode::Hybrid, Some(Backend::Mock(MockBackend::new(replies))), None)`.
A valid mock plan reply:
`{"tasks":[{"key":"a","title":"Do a","description":"","parent":"","depends_on":[],"acceptance_criteria":["a ok"],"estimate_minutes":10},
           {"key":"b","title":"Do b","description":"","parent":"","depends_on":["a"],"acceptance_criteria":["b ok"],"estimate_minutes":10}]}`

1. `initialize` echoes a supported protocolVersion, falls back for an unknown one, and reports serverInfo.name "commonshell".
2. A notification (`{"jsonrpc":"2.0","method":"notifications/initialized"}`) returns None; a blank line returns None.
3. `tools/list` returns exactly the 7 tool names above.
4. Full flow: create_goal with plan=true -> 2 tasks, backend "local"; get_next_task returns "Do a"; complete_task pass on it -> next is "Do b"; complete_task pass on b -> goal_closed true.
5. complete_task with result "fail" -> attempt_number 1, task status "todo".
6. Errors: unknown method -> -32601; unknown tool -> -32602; complete_task with unknown task_id -> isError true; create_goal without title -> isError true; invalid JSON line -> -32700 with id null.
