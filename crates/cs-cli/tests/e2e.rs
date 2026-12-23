//! End-to-end tests: run the real `cs` binary against a fake Ollama server.
//! `cargo test -p cs-cli -- --ignored` also runs against the real local model.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};

const CS: &str = env!("CARGO_BIN_EXE_cs");

fn plan_reply() -> Value {
    let t = |key: &str, parent: &str, deps: &[&str]| {
        json!({"key": key, "title": format!("Do {key}"), "description": format!("about {key}"), "parent": parent,
               "depends_on": deps, "acceptance_criteria": [format!("{key} verified")], "estimate_minutes": 20})
    };
    json!({"tasks": [t("setup", "", &[]), t("ui", "", &["setup"]), t("ui_a", "ui", &[]), t("ui_b", "ui", &["ui_a"])]})
}

/// Minimal HTTP server answering every `/api/chat` with `reply` as the model output.
/// Returns its base URL and the request bodies it received.
fn fake_ollama(reply: Value) -> (String, Arc<Mutex<Vec<Value>>>) {
    fake_ollama_with(move |_| reply.clone())
}

/// Like `fake_ollama`, but the model output is computed from the request body.
fn fake_ollama_with(
    reply: impl Fn(&Value) -> Value + Send + 'static,
) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let content = reply(&request).to_string();
            seen2.lock().unwrap().push(request);
            let resp = json!({
                "message": {"content": content},
                "prompt_eval_count": 100,
                "eval_count": 50,
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                resp.len()
            )
            .unwrap();
        }
    });
    (url, seen)
}

struct Env {
    home: tempfile::TempDir,
}

impl Env {
    fn new(ollama_url: &str, model: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            format!("[llm]\nmode = \"local\"\nollama_host = \"{ollama_url}\"\nlocal_model = \"{model}\"\n"),
        )
        .unwrap();
        Self { home }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(CS);
        c.env("COMMONSHELL_HOME", self.home.path())
            .env_remove("ANTHROPIC_API_KEY");
        c
    }

    fn cs(&self, args: &[&str]) -> String {
        let out = self.cmd().args(args).output().unwrap();
        assert_success(&out, args);
        String::from_utf8(out.stdout).unwrap()
    }

    fn cs_fails(&self, args: &[&str]) -> String {
        let out = self.cmd().args(args).output().unwrap();
        assert!(!out.status.success(), "expected failure: cs {args:?}");
        String::from_utf8(out.stderr).unwrap()
    }

    fn next_json(&self) -> Vec<Value> {
        serde_json::from_str::<Vec<Value>>(&self.cs(&["next", "-n", "10", "--json"])).unwrap()
    }
}

fn assert_success(out: &Output, args: &[&str]) {
    assert!(
        out.status.success(),
        "cs {args:?} failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn titles(tasks: &[Value]) -> Vec<&str> {
    tasks.iter().map(|t| t["title"].as_str().unwrap()).collect()
}

fn goal_id(add_output: &str) -> &str {
    add_output.split_whitespace().nth(2).unwrap()
}

#[test]
fn cli_full_lifecycle() {
    let (url, seen) = fake_ollama(plan_reply());
    let env = Env::new(&url, "fake-model");

    let out = env.cs(&[
        "add",
        "Ship the settings page",
        "-d",
        "with dark mode",
        "--plan",
    ]);
    assert!(
        out.contains("Planned 4 tasks with local model (fake-model)"),
        "{out}"
    );
    let gid = goal_id(&out).to_string();

    // The planner prompt reached the model with the goal and a JSON schema.
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(req["model"], "fake-model");
    assert!(
        req["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("Ship the settings page")
    );
    assert_eq!(req["format"]["required"], json!(["tasks"]));
    assert!(req["options"]["num_ctx"].as_u64().unwrap() >= 16384);

    // Only "setup" is actionable at first.
    let next = env.next_json();
    assert_eq!(titles(&next), ["Do setup"]);
    let setup = next[0]["id"].as_str().unwrap().to_string();

    // A failed attempt keeps it queued and shows in history.
    env.cs(&["start", &setup]);
    let out = env.cs(&[
        "done",
        &setup,
        "--result",
        "fail",
        "--notes",
        "missing env var",
    ]);
    assert!(out.contains("attempt 1 failed"), "{out}");
    assert_eq!(titles(&env.next_json()), ["Do setup"]);
    let out = env.cs(&["done", &setup, "--notes", "fixed"]);
    assert!(out.contains("Next:") && out.contains("Do ui_a"), "{out}");
    let show = env.cs(&["show", &setup]);
    assert!(
        show.contains("fail — missing env var")
            && show.contains("pass — fixed")
            && show.contains("☑"),
        "{show}"
    );

    // Subtasks: ui_b waits for ui_a; blocking ui_a empties the queue.
    let ui_a = env.next_json()[0]["id"].as_str().unwrap().to_string();
    env.cs(&["block", &ui_a]);
    assert!(env.next_json().is_empty());
    env.cs(&["unblock", &ui_a]);
    env.cs(&["done", &ui_a]);
    let ui_b = env.next_json();
    assert_eq!(titles(&ui_b), ["Do ui_b"]);

    // Parent can't be completed directly while it has open subtasks.
    let parent = ui_b[0]["parent_id"].as_str().unwrap().to_string();
    assert!(env.cs_fails(&["done", &parent]).contains("open subtask"));

    let out = env.cs(&["done", ui_b[0]["id"].as_str().unwrap()]);
    assert!(
        out.contains("all subtasks done") && out.contains(&format!("Goal {gid} complete")),
        "{out}"
    );

    // Finished goals are hidden unless --all.
    assert!(env.cs(&["list"]).contains("No goals yet"));
    assert!(env.cs(&["list", "--all"]).contains("[done]"));

    // Usage is logged per backend.
    let llm = env.cs(&["llm"]);
    assert!(
        llm.contains("plan") && llm.contains("local") && llm.contains("100"),
        "{llm}"
    );

    // Replanning a planned goal needs --replace.
    assert!(env.cs_fails(&["plan", &gid]).contains("--replace"));
}

#[test]
fn invalid_local_plan_without_claude_fails_cleanly() {
    // A plan with a cycle; local-only mode has nowhere to escalate.
    let bad = json!({"tasks": [
        {"key": "a", "title": "A", "description": "", "parent": "", "depends_on": ["b"], "acceptance_criteria": ["x"], "estimate_minutes": 5},
        {"key": "b", "title": "B", "description": "", "parent": "", "depends_on": ["a"], "acceptance_criteria": ["x"], "estimate_minutes": 5}
    ]});
    let (url, _) = fake_ollama(bad);
    let env = Env::new(&url, "fake-model");
    let err = env.cs_fails(&["add", "Loop", "--plan"]);
    assert!(err.contains("cycle"), "{err}");
    // The goal exists but has no tasks; the failure was recorded.
    assert!(env.cs(&["list"]).contains("Loop  [open]"));
    assert!(
        env.cs(&["llm"])
            .contains("plan          local         1       0")
    );
}

#[test]
fn mcp_session_over_stdio() {
    let (url, _) = fake_ollama(plan_reply());
    let env = Env::new(&url, "fake-model");
    let mut child = env
        .cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut id = 0;
    let mut send = |method: &str, params: Value| -> Value {
        id += 1;
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
        )
        .unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], id);
        v
    };

    let init = send(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e"}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "commonshell");
    let tools = send("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 29);
    // No microbrowser in this home: exec_js says how to open one.
    let js = send("tools/call", json!({"name": "exec_js", "arguments": {"script": "document.title"}}));
    assert_eq!(js["result"]["isError"], true);
    assert!(js["result"]["content"][0]["text"].as_str().unwrap().contains("no Commonshell microbrowser"), "{js}");
    // No run open and no connection code: the remote browser tool says what to do.
    let browsed = send("tools/call", json!({"name": "remote_browser", "arguments": {"action": "screenshot"}}));
    assert_eq!(browsed["result"]["isError"], true);
    assert!(browsed["result"]["content"][0]["text"].as_str().unwrap().contains("use start first"));
    // No Commonshell app is listening in this home: nothing is sent, and Claude is told why.
    let notified = send(
        "tools/call",
        json!({"name": "notify_user", "arguments": {"message": "Done"}}),
    );
    assert_eq!(notified["result"]["isError"], true);

    let created = send(
        "tools/call",
        json!({"name": "create_goal", "arguments": {"title": "Via MCP", "plan": true}}),
    );
    assert_eq!(created["result"]["isError"], false, "{created}");
    assert_eq!(
        created["result"]["structuredContent"]["tasks"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    // Work through every task via MCP.
    for _ in 0..3 {
        let next = send(
            "tools/call",
            json!({"name": "get_next_task", "arguments": {}}),
        );
        let task = next["result"]["structuredContent"]["tasks"][0].clone();
        send(
            "tools/call",
            json!({"name": "set_task_status", "arguments": {"task_id": task["id"], "status": "in_progress"}}),
        );
        let done = send(
            "tools/call",
            json!({"name": "complete_task", "arguments": {"task_id": task["id"], "result": "pass"}}),
        );
        assert_eq!(done["result"]["isError"], false, "{done}");
    }
    let next = send(
        "tools/call",
        json!({"name": "get_next_task", "arguments": {}}),
    );
    assert_eq!(next["result"]["structuredContent"]["tasks"], json!([]));

    let bad = send(
        "tools/call",
        json!({"name": "complete_task", "arguments": {"task_id": "nope99", "result": "pass"}}),
    );
    assert_eq!(bad["result"]["isError"], true);

    drop(stdin);
    assert!(child.wait().unwrap().success());

    // The CLI sees what the MCP session did (same data directory).
    let list = env.cs(&["list", "--all"]);
    assert!(list.contains("Via MCP  [done]"), "{list}");
}

/// Against the real local model: `cargo test -p cs-cli -- --ignored`.
#[test]
#[ignore]
fn real_local_model_plans_a_goal() {
    let env = Env::new("http://127.0.0.1:11434", "qwen3:30b-a3b");
    assert!(
        env.cs(&["llm"]).contains("ready"),
        "Ollama with qwen3:30b-a3b must be running"
    );
    let out = env.cs(&[
        "add",
        "Add a CSV export button to the reports page of a Flask app",
        "--plan",
    ]);
    assert!(out.contains("with local model"), "{out}");
    let next = env.next_json();
    assert!(!next.is_empty());
    assert!(
        next.iter()
            .all(|t| !t["criteria"].as_array().unwrap().is_empty())
    );
    assert!(Path::new(&env.home.path().join("commonshell.db")).exists());
}

fn is_reflection(req: &Value) -> bool {
    req["messages"][0]["content"]
        .as_str()
        .unwrap_or_default()
        .contains("extract reusable lessons")
}

fn user_prompt(req: &Value) -> &str {
    req["messages"][1]["content"].as_str().unwrap_or_default()
}

fn pattern_id(line: &str) -> String {
    // "<prefix>: <id> (<status>, ...)" or "<prefix> <id> (..."
    line.split(" (")
        .next()
        .unwrap()
        .rsplit([' ', ':'])
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn learning_loop_end_to_end() {
    let (url, seen) = fake_ollama_with(|req| {
        if is_reflection(req) {
            json!({"patterns": [{"trigger": "asserting totals on shop.example.com",
                                  "guidance": "waitForElementPresent css=#app[data-ready] before assertText on #total",
                                  "scope": "site", "scope_value": "shop.example.com", "confidence": 0.9}]})
        } else {
            plan_reply()
        }
    });
    let env = Env::new(&url, "fake-model");

    // 1. Teach a rule; it is approved and searchable.
    let out = env.cs(&[
        "learn",
        "When testing checkout on shop.example.com, use the staging card 4242",
        "--scope",
        "site:shop.example.com",
    ]);
    assert!(
        out.starts_with("Learned")
            && out.contains("approved")
            && out.contains("[site: shop.example.com]"),
        "{out}"
    );
    let rule_id = pattern_id(out.lines().next().unwrap());

    // 2. Planning a goal on that site includes the rule in the prompt.
    let out = env.cs(&[
        "add",
        "Write e2e tests for checkout on shop.example.com",
        "--plan",
    ]);
    assert!(out.contains("using 1 learned pattern"), "{out}");
    let gid = goal_id(&out).to_string();
    let plan_req = seen.lock().unwrap().last().unwrap().clone();
    assert!(user_prompt(&plan_req).contains(
        "Learned patterns:\n- When testing checkout on shop.example.com: use the staging card 4242"
    ));

    // A goal elsewhere does not get the site rule.
    let out = env.cs(&["add", "Write e2e tests for the admin dashboard", "--plan"]);
    assert!(!out.contains("learned pattern"), "{out}");

    // 3. An uneventful pass makes no reflection call; a failure with notes does.
    let calls_before = seen.lock().unwrap().len();
    let setup = env
        .next_json()
        .into_iter()
        .find(|t| t["goal_id"] == gid.as_str())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.cs(&["done", &setup]);
    assert_eq!(
        seen.lock().unwrap().len(),
        calls_before,
        "no LLM call for an uneventful pass"
    );

    let ui_a = env
        .next_json()
        .into_iter()
        .find(|t| t["title"] == "Do ui_a" && t["goal_id"] == gid.as_str())
        .unwrap();
    let out = env.cs(&[
        "done",
        ui_a["id"].as_str().unwrap(),
        "--result",
        "fail",
        "--notes",
        "assertText #total ran before prices loaded",
    ]);
    assert!(
        out.contains("Learned (review with `cs patterns inbox`)"),
        "{out}"
    );
    let reflect_req = seen.lock().unwrap().last().unwrap().clone();
    assert!(is_reflection(&reflect_req));
    assert!(user_prompt(&reflect_req).contains("assertText #total ran before prices loaded"));
    assert!(
        user_prompt(&reflect_req).contains("Existing patterns:"),
        "reflector sees related patterns"
    );

    // 4. The inbox shows it; editing approves it.
    let inbox = env.cs(&["patterns", "inbox"]);
    let learned_line = inbox
        .lines()
        .find(|l| l.contains("pending"))
        .unwrap_or_else(|| panic!("{inbox}"));
    let learned_id = pattern_id(learned_line);
    assert!(learned_line.contains("[site: shop.example.com]"));
    let out = env.cs(&[
        "patterns",
        "edit",
        &learned_id,
        "--then",
        "wait for css=#app[data-ready] before asserting #total",
    ]);
    assert!(
        out.contains("approved") && out.contains("before asserting #total"),
        "{out}"
    );
    assert!(env.cs(&["patterns", "inbox"]).contains("Inbox empty"));

    // Learned + taught patterns both come back for a related search on the site.
    let found = env.cs(&[
        "patterns",
        "search",
        "test the cart total on shop.example.com",
    ]);
    assert!(
        found.contains(&learned_id) && found.contains(&rule_id),
        "{found}"
    );

    // 5. Replanning is a correction: episode recorded, local planner charged.
    let out = env.cs(&[
        "plan",
        &gid,
        "--replace",
        "--reason",
        "tests must run against staging",
    ]);
    assert!(
        out.contains("Planned") && out.contains("using 2 learned patterns"),
        "{out}"
    );
    let llm = env.cs(&["llm"]);
    let plan_row = llm.lines().find(|l| l.starts_with("plan")).unwrap();
    let nums: Vec<i64> = plan_row
        .split_whitespace()
        .skip(2)
        .take(2)
        .map(|n| n.parse().unwrap())
        .collect();
    assert_eq!(
        nums[0] - nums[1],
        1,
        "one plan failure charged for the override: {plan_row}"
    );

    // 6. Feedback, reject, delete.
    env.cs(&["feedback", &gid, "up"]);
    env.cs(&["patterns", "reject", &rule_id]);
    let list = env.cs(&["patterns", "list"]);
    assert!(
        !list.contains(&rule_id) && env.cs(&["patterns", "list", "--all"]).contains("rejected")
    );
    env.cs(&["patterns", "delete", &rule_id]);
    assert!(!env.cs(&["patterns", "list", "--all"]).contains(&rule_id));

    // 7. Every event is in the episode log.
    let eps = env.cs(&["episodes", "-n", "20"]);
    for kind in [
        "task [pass]",
        "task [fail]",
        "replan [corrected]",
        "feedback [up]",
    ] {
        assert!(eps.contains(kind), "missing {kind} in\n{eps}");
    }
    assert!(eps.contains("User's reason: tests must run against staging"));
}

/// The real local model reflecting on a failure: `cargo test -p cs-cli -- --ignored`.
#[test]
#[ignore]
fn real_local_model_reflects() {
    let env = Env::new("http://127.0.0.1:11434", "qwen3:30b-a3b");
    let out = env.cs(&[
        "add",
        "Write e2e tests for checkout on shop.example.com",
        "--plan",
    ]);
    let gid = goal_id(&out).to_string();
    let first = env
        .next_json()
        .into_iter()
        .find(|t| t["goal_id"] == gid.as_str())
        .unwrap();
    let out = env.cs(&[
        "done",
        first["id"].as_str().unwrap(),
        "--result",
        "fail",
        "--notes",
        "assertText on #total ran before prices loaded and saw $0.00; adding waitForElementPresent css=#app[data-ready] fixed it",
    ]);
    eprintln!("{out}");
    assert!(
        out.contains("Learned") || out.contains("Reinforced"),
        "{out}"
    );
    eprintln!("{}", env.cs(&["patterns", "list"]));
}
