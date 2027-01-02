//! `cs mcp`: Model Context Protocol server over stdio (JSON-RPC 2.0, one
//! message per line). Lets coding agents create, plan and work through tasks.
//! Only protocol messages go to stdout; diagnostics go to stderr.

use anyhow::{Context, Result, anyhow, bail};
use cs_core::learn::{self, AddOutcome, LearnReport, MatchContext, Scope};
use cs_core::llm::Router;
use cs_core::model::{Outcome, TaskStatus};
use cs_core::planner::{self, PlanResult};
use cs_core::store::{GoalContext, Store};
use cs_memory::{Feature, Features};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// The Video Editor's `video_*` tools.
mod video;

const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_NEXT: u64 = 20;

const INSTRUCTIONS: &str = "Commonshell tracks goals broken into tasks with acceptance criteria. \
Call get_next_task to find the next actionable task, set_task_status with in_progress when you start, \
and complete_task with result pass or fail (plus notes) when you finish. Use create_goal with plan=true \
to turn a new goal into tasks.";

pub struct McpServer {
    store: Store,
    router: Router,
    /// Repo/languages of the directory the agent started us in.
    context: GoalContext,
    /// Fixed features (tests); otherwise read from the memory settings on
    /// every request, so turning a feature off applies at once.
    features: Option<Features>,
    /// The run `remote_browser start` holds open in a paired browser.
    remote: Option<cs_core::webtest::remote::Live>,
    /// The Video Editor's data folder and whether its tools are on (tests);
    /// otherwise its plugin data folder, on when the plugin is installed.
    video: Option<(bool, std::path::PathBuf)>,
}

enum CallError {
    UnknownTool(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for CallError {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

impl McpServer {
    pub fn new(store: Store, router: Router) -> Self {
        let context = std::env::current_dir()
            .map(|d| cs_core::context::detect(&d))
            .unwrap_or_default();
        Self {
            store,
            router,
            context,
            features: None,
            remote: None,
            video: None,
        }
    }

    /// What this server offers: tools of features turned off (`cs agent`)
    /// are neither listed nor callable.
    fn features(&self) -> Features {
        self.features.unwrap_or_else(|| {
            cs_memory::Config::load()
                .map(|c| c.features)
                .unwrap_or_default()
        })
    }

    pub async fn serve_stdio(mut self) -> Result<()> {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        let mut stdout = tokio::io::stdout();
        while let Some(line) = lines.next_line().await? {
            if let Some(resp) = self.handle_line(&line).await {
                stdout.write_all(resp.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
            }
        }
        Ok(())
    }

    pub async fn handle_line(&mut self, line: &str) -> Option<String> {
        if line.trim().is_empty() {
            return None;
        }
        let resp = match serde_json::from_str::<Value>(line) {
            Ok(msg) => self.handle(msg).await?,
            Err(e) => error(Value::Null, -32700, &format!("parse error: {e}")),
        };
        Some(resp.to_string())
    }

    pub async fn handle(&mut self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned()?;
        let method = msg["method"].as_str().unwrap_or_default();
        let params = &msg["params"];
        let result = match method {
            "initialize" => {
                let requested = params["protocolVersion"].as_str().unwrap_or_default();
                let version = PROTOCOL_VERSIONS
                    .iter()
                    .find(|v| **v == requested)
                    .unwrap_or(&PROTOCOL_VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "commonshell", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": if self.features().on(Feature::Goals) { INSTRUCTIONS } else { "" },
                })
            }
            "ping" => json!({}),
            "tools/list" => {
                let on = self.features();
                let tools: Vec<Value> = tools()
                    .into_iter()
                    .filter(|t| on.tool_on(t["name"].as_str().unwrap_or_default()))
                    .chain(if self.video_on() { video::tools() } else { Vec::new() })
                    .map(defer_unless_memory)
                    .collect();
                json!({ "tools": tools })
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                let empty = Map::new();
                let args = params["arguments"].as_object().unwrap_or(&empty);
                match self.call(name, args).await.map(with_miss_picture) {
                    // A screenshot: the picture itself, and the rest as text.
                    Ok(mut value) if value.get("_image").is_some() => {
                        let image = value.as_object_mut().and_then(|o| o.remove("_image")).unwrap_or_default();
                        json!({
                            "content": [
                                {"type": "image", "data": image["data"], "mimeType": image["mimeType"]},
                                {"type": "text", "text": serde_json::to_string(&value).unwrap_or_default()},
                            ],
                            "isError": false,
                        })
                    }
                    Ok(value) => json!({
                        "content": [{"type": "text", "text": serde_json::to_string(&value).unwrap_or_default()}],
                        "structuredContent": value,
                        "isError": false,
                    }),
                    Err(CallError::Failed(e)) => json!({
                        "content": [{"type": "text", "text": format!("{e:#}")}],
                        "isError": true,
                    }),
                    Err(CallError::UnknownTool(name)) => {
                        return Some(error(id, -32602, &format!("unknown tool: {name}")));
                    }
                }
            }
            _ => return Some(error(id, -32601, &format!("method not found: {method}"))),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn video_on(&self) -> bool {
        self.video.as_ref().map_or_else(cs_core::video::installed, |(on, _)| *on)
    }

    fn video_root(&self) -> Result<std::path::PathBuf> {
        match &self.video {
            Some((_, root)) => Ok(root.clone()),
            None => cs_core::video::root(),
        }
    }

    /// The `remote_browser` tool: a run held open in a paired browser.
    async fn remote_browser(&mut self, action: &str, browser: Option<&str>, a: &Map<String, Value>) -> Result<Value> {
        use cs_core::webtest::remote::{DEFAULT_CONNECT_TIMEOUT, Live};
        // A run the person ended in the browser is gone.
        if self.remote.as_ref().is_some_and(|l| l.link.ended().is_some() && !l.recording()) {
            self.remote = None;
        }
        match action {
            "start" => {
                if let Some(live) = &self.remote {
                    bail!("a run is already open in {}; use stop first", live.browser);
                }
                let name = a.get("name").and_then(Value::as_str).unwrap_or("Commonshell session");
                let secs = a.get("timeout_secs").and_then(Value::as_u64).unwrap_or(DEFAULT_CONNECT_TIMEOUT.as_secs());
                let code = a.get("code").and_then(Value::as_str).or(browser);
                let live = Live::start(name, code, std::time::Duration::from_secs(secs.clamp(5, 600))).await?;
                let v = json!({"started": true, "tab": live.link.hello.tab, "url": live.link.hello.url});
                self.remote = Some(live);
                Ok(v)
            }
            "stop" => {
                let live = self.remote.take().context("no run is open; use start first")?;
                Ok(match live.stop().await {
                    Some(Ok(r)) => json!({"stopped": true, "video": r.path, "frames": r.frames, "seconds": r.secs}),
                    Some(Err(e)) => json!({"stopped": true, "video_error": format!("{e:#}")}),
                    None => json!({"stopped": true}),
                })
            }
            _ => {
                let live = self.remote.as_mut().context("no run is open in a remote browser; use start first")?;
                match action {
                    "screenshot" => {
                        let (path, data) = live.screenshot().await?;
                        Ok(json!({"path": path, "_image": {"data": data, "mimeType": "image/png"}}))
                    }
                    "record_start" => {
                        let fps = a.get("fps").and_then(Value::as_u64).unwrap_or(5) as u32;
                        live.record_start(fps)?;
                        Ok(json!({"recording": true}))
                    }
                    "record_stop" => {
                        let r = live.record_stop().await?;
                        Ok(json!({"video": r.path, "frames": r.frames, "seconds": r.secs}))
                    }
                    "navigate" => {
                        let url = a.get("url").and_then(Value::as_str).context("navigate needs args.url")?;
                        live.link.call("navigate", json!({"url": url}), std::time::Duration::from_secs(60)).await
                    }
                    "info" => live.link.call("info", json!({}), std::time::Duration::from_secs(30)).await,
                    other => bail!("unknown remote_browser action {other:?}"),
                }
            }
        }
    }

    async fn call(&mut self, name: &str, args: &Map<String, Value>) -> Result<Value, CallError> {
        if let Some(f) = Feature::of_tool(name).filter(|f| !self.features().on(*f)) {
            return Err(anyhow!(
                "`{name}` is turned off in Commonshell (turn it on with `cs agent on {}`)",
                f.name()
            )
            .into());
        }
        let store = &mut self.store;
        let value = match name {
            "create_goal" => {
                let goal = store.create_goal(
                    &req_str(args, "title")?,
                    opt_str(args, "description")?.unwrap_or_default(),
                    &self.context,
                )?;
                let mut out = json!({"goal": goal});
                if opt_bool(args, "plan")?.unwrap_or(false) {
                    let r = planner::plan_goal(store, &self.router, &goal.id, false).await?;
                    merge(&mut out, plan_json(r));
                }
                out
            }
            "plan_goal" => {
                let goal_id = req_str(args, "goal_id")?;
                if opt_bool(args, "replace")?.unwrap_or(false) {
                    let reason = opt_str(args, "reason")?.unwrap_or_default();
                    let (r, report) =
                        learn::replan(store, &self.router, &goal_id, reason, true).await?;
                    let mut out = plan_json(r);
                    merge(&mut out, json!({"learning": learning_json(&report)}));
                    out
                } else {
                    plan_json(planner::plan_goal(store, &self.router, &goal_id, false).await?)
                }
            }
            "list_goals" => {
                let include_done = opt_bool(args, "include_done")?.unwrap_or(false);
                let goals = store
                    .goals(include_done)?
                    .into_iter()
                    .map(|g| Ok(json!({"tasks": store.tasks_for_goal(&g.id)?, "goal": g})))
                    .collect::<Result<Vec<_>>>()?;
                json!({"goals": goals})
            }
            "get_next_task" => {
                let count = match args.get("count") {
                    None => 1,
                    Some(v) => v
                        .as_u64()
                        .filter(|n| *n >= 1)
                        .context("count must be a positive integer")?,
                };
                let goal_id = opt_str(args, "goal_id")?;
                let tasks = store.next_tasks(goal_id, count.min(MAX_NEXT) as usize)?;
                // What was learned about work like the first task, failures with
                // their reasons first, so the agent starts past the known dead ends.
                let learnings = tasks
                    .first()
                    .map(|t| task_learnings(&format!("{}\n{}", t.title, t.description)))
                    .unwrap_or_default();
                json!({"tasks": tasks, "learnings": learnings})
            }
            "get_task" => json!({"task": store.task(&req_str(args, "task_id")?)?}),
            "set_task_status" => {
                let status: TaskStatus = req_str(args, "status")?.parse()?;
                if status == TaskStatus::Done {
                    return Err(anyhow!("use complete_task to finish a task").into());
                }
                let id = req_str(args, "task_id")?;
                if let Some(context) = opt_str(args, "context")? {
                    store.update_task(&id, None, Some(context))?;
                }
                json!({"task": store.set_task_status(&id, status)?})
            }
            "complete_task" => {
                let outcome: Outcome = req_str(args, "result")?.parse()?;
                let notes = opt_str(args, "notes")?.unwrap_or_default();
                let c = store.complete_task(&req_str(args, "task_id")?, outcome, notes)?;
                let report = learn::after_task_result(store, &self.router, &c, notes, true).await?;
                json!({
                    "task": c.task,
                    "attempt_number": c.attempt_number,
                    "parent_closed": c.parent_closed,
                    "goal_closed": c.goal_closed,
                    "learning": learning_json(&report),
                    "next": store.next_tasks(None, 1)?,
                })
            }
            "add_pattern" => {
                let scope: Scope = opt_str(args, "scope")?.unwrap_or("global").parse()?;
                let value = opt_str(args, "scope_value")?.unwrap_or_default();
                let outcome = learn::learn_rule(
                    store,
                    &req_str(args, "trigger")?,
                    &req_str(args, "guidance")?,
                    scope,
                    value,
                )?;
                change_json(&outcome)
            }
            "run_web_test" => {
                let mobile = opt_bool(args, "mobile")?.unwrap_or(false);
                let target = cs_core::webtest::Target::resolve(cs_core::webtest::TargetChoice {
                    target: opt_str(args, "target")?.map(String::from),
                    shared_browser: opt_bool(args, "shared_browser")?.unwrap_or(false),
                    appium: opt_str(args, "appium_url")?.map(String::from),
                    platform: None,
                    app: opt_str(args, "app")?.map(String::from),
                    device: opt_str(args, "device")?.map(String::from),
                    browser: opt_str(args, "remote_browser")?.map(String::from),
                    headed: false,
                    mobile,
                })?;
                let steps = opt_str(args, "steps")?.map(cs_core::webtest::runner::Steps::parse).transpose()?;
                if steps.is_some() && opt_str(args, "side_path")?.is_none() {
                    return Err(anyhow!("steps needs side_path (and usually test_name)").into());
                }
                let config = cs_core::config::Config::load()?;
                let req = cs_core::webtest::TestRequest {
                    url: opt_str(args, "url")?.map(String::from),
                    verify: opt_str(args, "verify")?.unwrap_or_default().to_string(),
                    side: opt_str(args, "side_path")?.map(|p| {
                        (
                            p.into(),
                            opt_str(args, "test_name").ok().flatten().map(String::from),
                        )
                    }),
                    task_id: opt_str(args, "task_id")?.map(String::from),
                    visual: opt_bool(args, "visual")?.unwrap_or(true),
                    save: cs_core::webtest::SaveTo::Auto,
                    headed: false,
                    // A few steps aren't a whole test to learn from.
                    reflect: steps.is_none(),
                    cwd: std::env::current_dir().context("no working directory")?,
                    mobile,
                    live: cs_core::webtest::connect_live(),
                    target,
                    steps,
                };
                let reports =
                    cs_core::webtest::run(store, &self.router, &config.test, &req).await?;
                let runs: Vec<Value> = reports
                    .iter()
                    .map(|r| {
                        json!({
                            "run": r.run,
                            "test_written_by": r.plan_backend.map(|b| b.as_str()),
                            "patterns_used": r.patterns_used,
                            "visual_skipped": r.visual_skipped,
                            "learning": learning_json(&r.learning),
                        })
                    })
                    .collect();
                json!({"passed": reports.iter().all(|r| r.run.status == "pass"), "runs": runs})
            }
            "search_patterns" => {
                let query = req_str(args, "query")?;
                let limit = match args.get("limit") {
                    None => 5,
                    Some(v) => v
                        .as_u64()
                        .filter(|n| *n >= 1)
                        .context("limit must be a positive integer")?
                        .min(MAX_NEXT),
                };
                let ctx = MatchContext {
                    text: query.clone(),
                    repo: self.context.repo.clone(),
                    languages: self.context.languages.clone(),
                };
                let hits: Vec<Value> = store
                    .search_patterns(&query, &ctx, limit as usize)?
                    .into_iter()
                    .map(|(p, sim)| json!({"pattern": p, "similarity": sim}))
                    .collect();
                json!({"patterns": hits})
            }
            "memory_record" => {
                // Agents often guess `content` for the text (seen in real sessions).
                let key = if !args.contains_key("text") && args.contains_key("content") { "content" } else { "text" };
                let text = req_str(args, key)?;
                let space = opt_str(args, "space")?.map(cs_memory::Space::parse).transpose()?;
                let kind = cs_memory::Kind::parse(opt_str(args, "kind")?.unwrap_or("note"));
                let project = opt_str(args, "project")?.map(str::to_string);
                let reason =
                    cs_memory::Reason::new(opt_str(args, "why")?, opt_str(args, "instead")?);
                let team = opt_str(args, "team")?.map(str::to_string);
                let supersedes: Vec<String> = match args.get("supersedes") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::String(s)) => vec![s.clone()],
                    Some(v) => serde_json::from_value(v.clone()).context("supersedes must be a list of learning ids")?,
                };
                tokio::task::spawn_blocking(move || {
                    record_learning(space, kind, project, &text, reason, team.as_deref(), &supersedes)
                })
                .await
                .map_err(anyhow::Error::from)??
            }
            "exec_step" => {
                let cmd = cs_core::webtest::side::SideCommand::new(
                    &req_str(args, "command")?,
                    opt_str(args, "target")?.unwrap_or_default(),
                    opt_str(args, "value")?.unwrap_or_default(),
                );
                let config = cs_core::config::Config::load()?;
                let live = cs_core::webtest::connect_live();
                let out = cs_core::webtest::exec::exec_step(&config.test, &cmd, opt_str(args, "url")?, live.as_ref()).await?;
                exec_json(&out)?
            }
            "exec_test" => {
                if opt_bool(args, "clear_vars")?.unwrap_or(false) {
                    cs_core::webtest::exec::clear_vars();
                }
                let case = args.get("commands").context("commands is required")?;
                let cmds = cs_core::webtest::exec::parse_test_case(&case.to_string(), None)?;
                let config = cs_core::config::Config::load()?;
                let live = cs_core::webtest::connect_live();
                let out = cs_core::webtest::exec::exec_test(&config.test, &cmds, opt_str(args, "url")?, live.as_ref()).await?;
                serde_json::to_value(&out).map_err(anyhow::Error::from)?
            }
            "page_snapshot" | "page_find" => {
                use cs_core::webtest::scan::{Scan, ScanOptions, ScanTarget};
                let query = if name == "page_find" { Some(req_str(args, "query")?) } else { None };
                let scan = match &query {
                    Some(q) => Scan::Find(q),
                    None if opt_bool(args, "changes")?.unwrap_or(false) => Scan::Changes,
                    None => Scan::Snapshot,
                };
                let target = match opt_str(args, "target")?.unwrap_or("microbrowser") {
                    "microbrowser" => ScanTarget::Microbrowser,
                    "android" => ScanTarget::Android {
                        appium: opt_str(args, "appium")?.unwrap_or(cs_core::webtest::target::DEFAULT_APPIUM_URL).to_string(),
                    },
                    other => return Err(anyhow!("target {other:?}: use microbrowser or android").into()),
                };
                let default = if query.is_some() { 5 } else { 150 };
                let opts = ScanOptions {
                    within: opt_str(args, "within")?.map(String::from),
                    max: args.get("max").and_then(Value::as_u64).unwrap_or(default).clamp(1, 500) as usize,
                    text: opt_bool(args, "text")?.unwrap_or(false),
                    viewport: opt_bool(args, "viewport")?.unwrap_or(false),
                };
                let config = cs_core::config::Config::load()?;
                let live = cs_core::webtest::connect_live();
                cs_core::webtest::scan::page_scan(scan, &target, &opts, &config.test, live.as_ref()).await?
            }
            "page_screenshot" => {
                let live = cs_core::webtest::connect_live();
                let (png, url, title) = cs_core::webtest::exec::page_screenshot(live.as_ref()).await?;
                json!({"url": url, "title": title,
                    "_image": {"data": png, "mimeType": "image/png"}})
            }
            "side_read" => cs_core::webtest::side_edit::side_read(std::path::Path::new(&req_str(args, "side_path")?), opt_str(args, "test_name")?)?,
            "side_add_step" | "side_update_step" => {
                let path = std::path::PathBuf::from(req_str(args, "side_path")?);
                let test = req_str(args, "test_name")?;
                let cmd = cs_core::webtest::side::SideCommand::new(
                    &req_str(args, "command")?,
                    opt_str(args, "target")?.unwrap_or_default(),
                    opt_str(args, "value")?.unwrap_or_default(),
                );
                let step = args.get("step").map(|v| v.as_u64().filter(|n| *n >= 1).context("step must be a step number from 1")).transpose()?;
                let config = cs_core::config::Config::load()?;
                let live = cs_core::webtest::connect_live();
                if name == "side_add_step" {
                    cs_core::webtest::side_edit::side_add_step(&config.test, &path, &test, cmd, step.map(|n| n as usize), opt_str(args, "url")?, live.as_ref()).await?
                } else {
                    let n = step.context("step is required")? as usize;
                    cs_core::webtest::side_edit::side_update_step(&config.test, &path, &test, n, cmd, live.as_ref()).await?
                }
            }
            "side_remove_step" => {
                let n = args.get("step").and_then(Value::as_u64).filter(|n| *n >= 1).context("step is required (from 1)")? as usize;
                cs_core::webtest::side_edit::side_remove_step(std::path::Path::new(&req_str(args, "side_path")?), &req_str(args, "test_name")?, n)?
            }
            "exec_js" => {
                let script = req_str(args, "script")?;
                let js_args = match args.get("args") {
                    None | Some(Value::Null) => vec![],
                    Some(Value::Array(a)) => a.clone(),
                    Some(_) => return Err(anyhow!("args must be an array").into()),
                };
                let live = cs_core::webtest::connect_live();
                let out = cs_core::webtest::exec::exec_js(&script, js_args, live.as_ref()).await?;
                exec_json(&out)?
            }
            "remote_browser" => {
                let action = req_str(args, "action")?;
                let browser = opt_str(args, "browser")?.map(str::to_string);
                let a = args.get("args").and_then(Value::as_object).cloned().unwrap_or_default();
                self.remote_browser(&action, browser.as_deref(), &a).await?
            }
            "notify_user" => {
                let title = opt_str(args, "title")?.map(str::to_string);
                let message = req_str(args, "message")?;
                // Socket I/O with a timeout: keep it off the async runtime.
                tokio::task::spawn_blocking(move || notify_user(title.as_deref(), &message))
                    .await
                    .map_err(anyhow::Error::from)??
            }
            "prior_work" => {
                let query = req_str(args, "query")?;
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(3).clamp(1, 5) as usize;
                tokio::task::spawn_blocking(move || prior_work(&query, limit))
                    .await
                    .map_err(anyhow::Error::from)??
            }
            "memory_delete" => {
                let id = req_str(args, "id")?.to_string();
                tokio::task::spawn_blocking(move || -> Result<Value> {
                    let cfg = cs_memory::Config::load()?;
                    let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
                    let (e, reach) = cs_memory::forget::delete(&ledger, &id)?;
                    Ok(json!({"deleted": e.uuid, "text": e.full_text(), "result": reach.describe(&e)}))
                })
                .await
                .map_err(anyhow::Error::from)??
            }
            "memory_search" => {
                let query = req_str(args, "query")?;
                let space = opt_str(args, "space")?
                    .map(cs_memory::Space::parse)
                    .transpose()?;
                let limit = match args.get("limit") {
                    None => 10,
                    Some(v) => v
                        .as_u64()
                        .filter(|n| *n >= 1)
                        .context("limit must be a positive integer")?
                        .min(MAX_MEMORY_RESULTS),
                } as usize;
                let entities = args
                    .get("entities")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                tokio::task::spawn_blocking(move || search_memory(&query, space, limit, entities))
                    .await
                    .map_err(anyhow::Error::from)??
            }
            "library_search" | "library_read" | "library_list" => {
                let args = Value::Object(args.clone());
                let name = name.to_string();
                tokio::task::spawn_blocking(move || cs_library::api::dispatch(&name, &args))
                    .await
                    .map_err(anyhow::Error::from)??
            }
            _ if name.starts_with("video_") && video::is_tool(name) => {
                if !self.video_on() {
                    return Err(anyhow!(
                        "the Video Editor plugin isn't installed: ask the user to install it from Tools → Plugins in \
                         Commonshell (or run `cs plugin install {}`)",
                        cs_core::video::PLUGIN_ID
                    )
                    .into());
                }
                let root = self.video_root()?;
                let (name, args) = (name.to_string(), args.clone());
                tokio::task::spawn_blocking(move || video::call(&root, &name, &args))
                    .await
                    .map_err(anyhow::Error::from)??
            }
            _ => return Err(CallError::UnknownTool(name.to_string())),
        };
        Ok(value)
    }
}

/// Learnings relevant to a task (local search), failures first, as text.
fn task_learnings(task: &str) -> Vec<String> {
    let Ok(cfg) = cs_memory::Config::load() else { return Vec::new() };
    let Ok(ledger) = cs_memory::Ledger::open(&cfg.ledger_path()) else { return Vec::new() };
    let project = std::env::current_dir().ok().map(|d| cs_memory::project_name(&d));
    let mut hits = cs_memory::search::search(&ledger, task, None, project.as_deref(), 5).unwrap_or_default();
    hits.sort_by_key(|h| h.episode.kind != cs_memory::Kind::Failed);
    hits.into_iter()
        .take(3)
        .map(|h| format!("[{}] {}", h.episode.kind.as_str(), h.episode.full_text()))
        .collect()
}

/// Earlier research like `query` (fresh, best first), for `prior_work`.
fn prior_work(query: &str, limit: usize) -> Result<Value> {
    let cfg = cs_memory::Config::load()?;
    let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
    let project = std::env::current_dir().ok().map(|d| cs_memory::project_name(&d));
    let session = std::env::var("CLAUDE_CODE_SESSION_ID").ok();
    let hits = cs_memory::research::find(&ledger, query, project.as_deref(), 0.55, limit)?;
    let found: Vec<Value> = hits
        .iter()
        .map(|(r, sim)| {
            let _ = cs_memory::research::record_use(&ledger, &r.learning, session.as_deref(), query, "tool");
            json!({
                "question": r.question,
                "researched_at": r.date(),
                "source_url": r.sources.first(),
                "days_ago": r.age_days(),
                "conclusion": r.conclusion,
                "sources": r.sources,
                "searches": r.queries,
                "similarity": (sim * 100.0).round() / 100.0,
            })
        })
        .collect();
    Ok(json!({"research": found, "note": if found.is_empty() { "Nothing researched on this recently." } else { "Earlier findings: check they still hold before relying on them." }}))
}

fn plan_json(r: PlanResult) -> Value {
    json!({
        "backend": r.backend.as_str(),
        "model": r.model,
        "escalations": r.escalations.iter().map(|(b, e)| format!("{}: {e}", b.as_str())).collect::<Vec<_>>(),
        // Fast-tracked: the earlier goal whose plan was reused (no model call).
        "from_goal": r.from_template.as_ref().map(|(g, _)| g),
        "tasks": r.tasks,
    })
}

fn change_json(c: &AddOutcome) -> Value {
    let (kind, p) = match c {
        AddOutcome::Added(p) => ("added", p),
        AddOutcome::Merged(p) => ("merged", p),
        AddOutcome::Rejected(p) => ("matches_rejected", p),
    };
    json!({"change": kind, "pattern": p})
}

fn learning_json(r: &LearnReport) -> Value {
    json!({
        "episode_id": r.episode_id,
        "patterns": r.changes.iter().map(change_json).collect::<Vec<_>>(),
        "reflect_error": r.reflect_error,
    })
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(a), Value::Object(b)) = (into.as_object_mut(), from) {
        a.extend(b);
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn req_str(args: &Map<String, Value>, key: &str) -> Result<String> {
    match args.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(Value::String(_)) | None => bail!("missing required argument {key:?}"),
        Some(_) => bail!("argument {key:?} must be a string"),
    }
}

fn opt_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => bail!("argument {key:?} must be a string"),
    }
}

fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => bail!("argument {key:?} must be a boolean"),
    }
}

/// Store a learning in the memory ledger and hand it to the graph right away
/// (queued for the next sync if the graph is down).
const MAX_MEMORY_RESULTS: u64 = 30;

/// Search the memory graph through Commonshell, so agent sessions need no
/// Graphiti MCP server of their own (its instructions and tool list would be
/// in every request) and never see its write or delete tools.
fn search_memory(
    query: &str,
    space: Option<cs_memory::Space>,
    limit: usize,
    entities: bool,
) -> Result<Value> {
    let cfg = cs_memory::Config::load()?;
    let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
    let project = std::env::current_dir()
        .ok()
        .map(|d| cs_memory::project_name(&d));
    // Local search always: no network, no LLM.
    let hits = cs_memory::search::search(&ledger, query, space, project.as_deref(), limit)?;
    // Counted for the Knowledge screen: learnings put to use.
    let given: Vec<String> = hits.iter().map(|h| h.episode.uuid.clone()).collect();
    let _ = cs_memory::knowledge::record_uses(&ledger, &given, "search");
    let learnings: Vec<Value> = hits
            .into_iter()
            .map(|h| {
                let e = &h.episode;
                json!({
                    "text": e.full_text(),
                    "kind": e.kind.as_str(),
                    "space": e.space,
                    "author": e.author,
                    "project": e.project,
                    "created_at": e.created_at,
                    "older": h.older,
                    "id": e.uuid,
                })
            })
            .collect();
    let mut out = json!({"learnings": learnings});
    // The memory graph adds its facts when it is turned on and reachable.
    if cfg.features.on(Feature::MemoryGraph) {
        let groups = match space {
            Some(s) => vec![s.as_str()],
            None => vec!["private", "team"],
        };
        match cs_memory::graphiti::Graphiti::connect(&cfg) {
            Ok(mut g) => {
                out["facts"] = json!(cs_memory::recall::distinct(
                    g.search_facts(query, &groups, limit)?,
                    &[]
                ));
                if entities {
                    let nodes = g.search_nodes(query, &groups, limit.min(5))?;
                    out["entities"] = nodes
                        .into_iter()
                        .map(|(name, summary)| json!({"name": name, "summary": summary}))
                        .collect();
                }
            }
            Err(e) => out["graph"] = json!(format!("memory graph unreachable: {e:#}")),
        }
    }
    Ok(out)
}

fn record_learning(
    space: Option<cs_memory::Space>,
    kind: cs_memory::Kind,
    project: Option<String>,
    text: &str,
    reason: cs_memory::Reason,
    team: Option<&str>,
    supersedes: &[String],
) -> Result<Value> {
    let cfg = cs_memory::Config::load()?;
    let ledger = cs_memory::Ledger::open(&cfg.ledger_path())?;
    let project = project.or_else(|| {
        std::env::current_dir()
            .ok()
            .map(|d| cs_memory::project_name(&d))
    });
    let session = std::env::var("CLAUDE_CODE_SESSION_ID").ok();
    let (space, team, sync) = crate::teams::route(&cfg, &ledger, space, team, text)?;
    let mut e = cs_memory::writeback::record(&cfg, &ledger, space, kind, project, text, reason, session.as_deref())?;
    // Which coding agent this MCP server serves (set for agents other than Claude).
    let agent = std::env::var("CS_AGENT_ENGINE").ok().filter(|a| !a.is_empty() && a != "claude");
    if team.is_some() || agent.is_some() {
        e.team = team;
        e.agent = agent;
        ledger.update(&e)?;
    }
    let graph = if !cfg.features.on(Feature::MemoryGraph) {
        "kept in the local ledger (the memory graph is turned off)".to_string()
    } else {
        match cs_memory::graphiti::ingest_pending(&cfg, &ledger) {
            Ok(_) => "added to the memory graph".to_string(),
            Err(err) => format!("memory graph offline, queued: {err:#}"),
        }
    };
    for old in supersedes {
        cs_memory::writeback::supersede(&ledger, old, &e, "replaced by a newer learning when it was recorded")?;
    }
    // The closest learnings already kept, so the agent can tell whether the
    // new one replaces one (then record it again with `supersedes`).
    let similar: Vec<Value> = cs_memory::writeback::similar(&ledger, &e, cs_memory::writeback::SIMILAR)
        .unwrap_or_default()
        .into_iter()
        .filter(|h| !supersedes.contains(&h.episode.uuid))
        .map(|h| json!({"id": h.episode.uuid, "kind": h.episode.kind.as_str(), "text": h.episode.full_text(), "created_at": h.episode.created_at}))
        .collect();
    let mut out = json!({"episode": e, "graph": graph, "sync": sync});
    if !supersedes.is_empty() {
        out["superseded"] = json!(supersedes);
    }
    if !similar.is_empty() {
        out["similar"] = json!(similar);
        out["note"] = json!(
            "These learnings already kept are close to the new one. If the new one replaces any (it corrects or updates \
it), call memory_record again with the same text and supersedes: [their ids]; the same text is not stored twice. \
Otherwise nothing more is needed."
        );
    }
    Ok(out)
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
    })
}

/// Agent sessions load this server with `alwaysLoad` (see
/// `cs_memory::stack::mcp_config`), so the memory tools are in the prompt from
/// the first turn: when they sat behind tool search, agents rarely searched
/// and guessed `memory_record`'s arguments. Every other tool stays deferred.
const ALWAYS_LOADED: [&str; 2] = ["memory_record", "memory_search"];

fn defer_unless_memory(mut t: Value) -> Value {
    if !ALWAYS_LOADED.contains(&t["name"].as_str().unwrap_or_default()) {
        t["_meta"] = json!({"anthropic/alwaysLoad": false});
    }
    t
}

fn tools() -> Vec<Value> {
    let id =
        |what: &str| json!({"type": "string", "description": format!("{what} id, e.g. k3x9qa")});
    vec![
        tool(
            "create_goal",
            "Create a goal. With plan=true, also break it into tasks with the planner.",
            json!({
                "title": {"type": "string"},
                "description": {"type": "string"},
                "plan": {"type": "boolean", "default": false},
            }),
            &["title"],
        ),
        tool(
            "plan_goal",
            "Break a goal into tasks and subtasks with dependencies and acceptance criteria. \
             replace=true replans the unfinished tasks of an already planned goal.",
            json!({
                "goal_id": id("Goal"),
                "replace": {"type": "boolean", "default": false},
                "reason": {"type": "string", "description": "With replace: why the old plan was wrong (used for learning)"},
            }),
            &["goal_id"],
        ),
        tool(
            "list_goals",
            "List goals with their tasks.",
            json!({"include_done": {"type": "boolean", "default": false}}),
            &[],
        ),
        tool(
            "get_next_task",
            "Get the next actionable tasks: open, unblocked, dependencies finished. In-progress tasks come first.",
            json!({
                "goal_id": id("Goal"),
                "count": {"type": "integer", "minimum": 1, "maximum": MAX_NEXT, "default": 1},
            }),
            &[],
        ),
        tool(
            "get_task",
            "Get one task with its acceptance criteria and dependencies.",
            json!({"task_id": id("Task")}),
            &["task_id"],
        ),
        tool(
            "set_task_status",
            "Change a task's status. Use complete_task to finish it. Pass context whenever you start, pause or \
             block a task, so it can be resumed later by you or anyone else.",
            json!({
                "task_id": id("Task"),
                "status": {"type": "string", "enum": ["todo", "in_progress", "blocked", "cancelled"]},
                "context": {"type": "string", "description": "Replaces the task's context: where it stands, the files involved, how to check it, what's left and what it's waiting on"},
            }),
            &["task_id", "status"],
        ),
        tool(
            "complete_task",
            "Record the result of working on a task. pass closes it (and its parent/goal when nothing is left); \
             fail records the attempt and keeps it in the queue. Returns the next task.",
            json!({
                "task_id": id("Task"),
                "result": {"type": "string", "enum": ["pass", "fail"]},
                "notes": {"type": "string", "description": "What was done, or why it failed"},
            }),
            &["task_id", "result"],
        ),
        tool(
            "add_pattern",
            "Teach a reusable rule. The planner sees relevant patterns when planning future goals.",
            json!({
                "trigger": {"type": "string", "description": "When it applies, e.g. 'testing pages on shop.example.com'"},
                "guidance": {"type": "string", "description": "What to do, e.g. 'wait for #app[data-ready] before asserting'"},
                "scope": {"type": "string", "enum": ["global", "repo", "language", "site"], "default": "global"},
                "scope_value": {"type": "string", "description": "Repo name, language or domain for non-global scopes"},
            }),
            &["trigger", "guidance"],
        ),
        tool(
            "run_web_test",
            "Test a web page (headless Chrome by default) or a phone app. Give url + verify to have a Selenium IDE \
             test written and run (saved to tests/commonshell/ when it passes), or side_path to run an existing .side \
             file. target picks where it runs: microbrowser (the browser in Commonshell, the user watches), headless, \
             external (a tab of the user's own Chrome through the Commonshell extension; the user must click Allow \
             in Chrome, so tell them first) or android/ios (through Appium; native apps need \
             side_path). Captures screenshots, console errors and failed requests; with a Claude key, also checks the \
             screenshots. Results feed the learning loop; with task_id the task is completed as pass/fail. \
             To check a test one step at a time, pass side_path + test_name + steps (e.g. \"3\"): in the microbrowser \
             or remote the step runs on the page as it is, on a fresh browser the earlier steps run first as setup.",
            json!({
                "url": {"type": "string"},
                "verify": {"type": "string", "description": "What must be true on the page"},
                "side_path": {"type": "string", "description": "Path to a .side file to run instead"},
                "test_name": {"type": "string", "description": "With side_path: run only this test"},
                "steps": {"type": "string", "description": "With side_path: run only these steps, numbered as the run prints them: 3, 2-5, 4- or 1,3"},
                "task_id": id("Task"),
                "visual": {"type": "boolean", "default": true},
                "mobile": {"type": "boolean", "default": false, "description": "Test the mobile web: phone-sized screen, touch, mobile user agent"},
                "target": {"type": "string", "enum": cs_core::webtest::TargetKind::names(), "default": "headless", "description": "Where to run: microbrowser (the browser the user has open in Commonshell, so they watch and can take over), headless, remote (a tab of Chrome on any computer, the user's own or an end user's, paired with Commonshell through the extension over the end-to-end encrypted link, after the person there clicks Allow), android or ios (Appium)"},
                "appium_url": {"type": "string", "description": "target android/ios: the Appium server (default http://127.0.0.1:4723)"},
                "device": {"type": "string", "description": "target android/ios: device or simulator name (iOS simulators need one)"},
                "app": {"type": "string", "description": "target android/ios: native app (.apk/.app/.ipa path or URL, or an installed app's id); without it, the phone's browser"},
                "remote_browser": {"type": "string", "description": "target remote: the browser's connection code (csb1.…) from the Commonshell Browser Link popup; else COMMONSHELL_BROWSER_CODE"},
                "shared_browser": {"type": "boolean", "default": false, "description": "Same as target microbrowser"},
            }),
            &[],
        ),
        tool(
            "search_patterns",
            "Find learned patterns relevant to a situation (uses the current repo and languages for scoped patterns).",
            json!({
                "query": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_NEXT, "default": 5},
            }),
            &["query"],
        ),
        tool(
            "memory_record",
            "Record a learning in Commonshell's learning memory: an approach that worked, one that failed and why, \
a decision, or an environment fact. A failed learning must give `why` (what made it fail) and should give `instead` \
when known; it is kept even after a later fix. Leave out space by default: it stays on this machine unless the user turned on sharing project \
learnings with their team. Use team only when the user asked to share it (it goes to teammates peer to peer and can't be \
taken back), private for what must never leave this machine.",
            json!({
                "text": {"type": "string", "description": "Self-contained: approach taken, outcome, and why"},
                "why": {"type": "string", "description": "kind=failed (required): what made the approach fail"},
                "instead": {"type": "string", "description": "kind=failed: what worked or should be done instead"},
                "team": {"type": "string", "description": "space=team: which team (name), when you're in several"},
                "kind": {"type": "string", "enum": ["worked", "failed", "decision", "environment", "note"]},
                "space": {"type": "string", "enum": ["private", "team"]},
                "project": {"type": "string", "description": "Defaults to the current repository"},
                "supersedes": {"type": "array", "items": {"type": "string"}, "description": "IDs of learnings this one replaces (from memory_search or a memory_record reply's similar list): they rank as older and stop being recalled"},
            }),
            &["text", "kind"],
        ),
        tool(
            "memory_search",
            "Search Commonshell's learning memory (what worked and what didn't, and why, in this and other projects, \
yours and your team's) for learnings relevant to a question. Results marked older have a newer learning on the same \
topic. entities=true also returns entity summaries when the optional memory graph is on.",
            json!({
                "query": {"type": "string", "description": "What you want to know, e.g. 'how to run the tests in demo-app'"},
                "space": {"type": "string", "enum": ["private", "team"], "description": "Only this space (default: both)"},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_MEMORY_RESULTS, "default": 10},
                "entities": {"type": "boolean", "default": false},
            }),
            &["query"],
        ),
        tool(
            "memory_delete",
            "Delete a learning from Commonshell's learning memory, only when the user asks for it. Its text is removed \
from this machine and won't come back by sync. One the user shared with a team (or any team learning, when they are a \
team admin) is also removed from teammates at the next team sync; someone else's only from this machine.",
            json!({
                "id": {"type": "string", "description": "The learning's id (from memory_search or memory_record)"},
            }),
            &["id"],
        ),
        tool(
            "prior_work",
            "Before researching something on the web, check whether it was researched before: earlier research \
(the question, sources and conclusion, dated) from this and other sessions. Use it if it answers the question and is \
recent enough; search again if it may be out of date.",
            json!({
                "query": {"type": "string", "description": "What you are about to research"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 5, "default": 3},
            }),
            &["query"],
        ),
        tool(
            "library_search",
            "Search the team library: files and codebases your team shared, indexed by meaning and by text. \
Returns collection, path, line range and a snippet. Nothing is downloaded; use library_read for the file.",
            json!({
                "query": {"type": "string", "description": "What you are looking for, in words or identifiers"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 50, "default": 10},
                "collection": {"type": "string", "description": "Only this collection"},
            }),
            &["query"],
        ),
        tool(
            "library_read",
            "Read a file from the team library (downloaded on first read, verified, then cached). \
At most 2000 lines per call; use start_line/end_line for long files.",
            json!({
                "collection": {"type": "string"},
                "path": {"type": "string"},
                "start_line": {"type": "integer", "minimum": 1},
                "end_line": {"type": "integer", "minimum": 1},
            }),
            &["collection", "path"],
        ),
        tool(
            "library_list",
            "List the collections in the team library (id, title, author, file count).",
            json!({}),
            &[],
        ),
        tool(
            "exec_step",
            "Run one Selenium IDE .side command in the Commonshell microbrowser (the browser the user watches) on the \
             page as it is, and return whether it worked, its error, and the page's URL and title. Use it to check each \
             step of a manual test case before adding it to the .side file. Same commands as run_web_test .side files \
             (open, click, type, select, assertText, waitForElementVisible, store..., executeScript, ...); variables set by \
             store commands carry over to the next call as ${name}. open with a full URL opens the microbrowser if it is \
             closed; open /path is relative to url, else to the page's origin. When its locator finds nothing, the \
             result has suggestions: the closest elements on the page, each with a locator that works (put one in and \
             run it again). After 3 misses in a row it also has a screenshot, for when the words don't find it.",
            json!({
                "command": {"type": "string", "description": "The command, e.g. click"},
                "target": {"type": "string", "description": "Locator or URL, as in a .side file (id=go, css=..., xpath=..., linkText=...)"},
                "value": {"type": "string", "description": "The value, e.g. the text to type or expect"},
                "url": {"type": "string", "description": "Base URL that open /path is relative to"},
            }),
            &["command"],
        ),
        tool(
            "exec_test",
            "Run a manual test case's steps in order in the Commonshell microbrowser, on the page as it is, as a .side \
             test runs: a failed verify* goes on, any other failure stops the case. Returns each step's result (numbered \
             from 1 in the order given), how many didn't run, and the page's URL and title. Use it to check a case's \
             steps together once each has worked with exec_step, before adding them to the .side file. A locator that \
             finds nothing comes back with suggestions (the closest elements, each with a locator that works); the 3rd \
             miss in a row also brings a screenshot.",
            json!({
                "commands": {"type": "array", "description": "The steps as .side commands: [{\"command\": \"click\", \"target\": \"id=go\", \"value\": \"\"}, ...]",
                    "items": {"type": "object", "properties": {"command": {"type": "string"}, "target": {"type": "string"}, "value": {"type": "string"}}, "required": ["command"]}},
                "url": {"type": "string", "description": "Base URL that open /path is relative to"},
                "clear_vars": {"type": "boolean", "description": "Forget variables stored by earlier exec calls first"},
            }),
            &["commands"],
        ),
        tool(
            "page_snapshot",
            "Read the screen as text, like a document scanner, instead of a screenshot (far fewer tokens): the \
             Commonshell microbrowser's page (URL, title) or, with target android, the Android app on the device (app, \
             screen; a tappable row is one line with the texts in it and its switch state). Then, in reading order, one line per heading, notice (alert, dialog) and visible \
             element one can act on, e.g. `button \"Sign in\" → id=signin`, `input:email \"Email\" = \"a@b.c\" (required) → name=email`, \
             `checkbox \"Remember me\" [ ] → id=remember`, `select \"Country\" = \"India\" {India|USA} → name=country`. \
             The text after → is a locator that finds only that element, ready for exec_step / side_add_step. After a \
             step, call it with changes=true to get only the lines added and removed since the last read.",
            json!({
                "changes": {"type": "boolean", "description": "Only what changed since the last page_snapshot of this screen (added / removed lines)"},
                "target": {"type": "string", "enum": ["microbrowser", "android"], "description": "microbrowser (default): the page open in the Commonshell microbrowser; android: the Android device's screen through Appium (the open Appium session, else a new one on whatever app is showing)"},
                "appium": {"type": "string", "description": "Appium server for target android (default http://127.0.0.1:4723)"},
                "within": {"type": "string", "description": "CSS selector to read only part of the page, e.g. form#signup"},
                "text": {"type": "boolean", "description": "Also the page's text blocks, in reading order (up to 6000 characters)"},
                "viewport": {"type": "boolean", "description": "Only what is on screen now, not the whole page"},
                "max": {"type": "integer", "description": "Most elements to list (default 150)"},
            }),
            &[],
        ),
        tool(
            "page_find",
            "Find the right element or text on the screen (the microbrowser's page, or the Android app with target android) by what it says or is for, e.g. \
             \"sign in button\", \"email\", \"wrong password\", \"Pay now\". Returns the few best matches (cheapest way to \
             pick a locator), each as a line with its locator and the heading it is under: \
             `button \"Pay now\" → id=pay  (under \"Payment\")`. Text matches have locators too, for assertText / verifyText.",
            json!({
                "query": {"type": "string", "description": "Words of the label, text, placeholder, name or id to look for"},
                "target": {"type": "string", "enum": ["microbrowser", "android"], "description": "microbrowser (default): the page open in the Commonshell microbrowser; android: the Android device's screen through Appium (the open Appium session, else a new one on whatever app is showing)"},
                "appium": {"type": "string", "description": "Appium server for target android (default http://127.0.0.1:4723)"},
                "within": {"type": "string", "description": "CSS selector to search only part of the page"},
                "viewport": {"type": "boolean", "description": "Only what is on screen now"},
                "max": {"type": "integer", "description": "Most matches (default 5)"},
            }),
            &["query"],
        ),
        tool(
            "page_screenshot",
            "A screenshot of the Commonshell microbrowser's page as it is now, with its URL and title.",
            json!({}),
            &[],
        ),
        tool(
            "side_read",
            "Read a .side file: its base URL and tests, each with numbered steps (the numbers side_update_step, \
             side_remove_step and run_web_test steps use).",
            json!({
                "side_path": {"type": "string"},
                "test_name": {"type": "string", "description": "Only this test"},
            }),
            &["side_path"],
        ),
        tool(
            "side_add_step",
            "Add one checked step to a test in a .side file: the command is run in the Commonshell microbrowser on the \
             page as it is first, and written only if it worked (comments are written as they are). Starts the file \
             (give url) or the test if new. This is how a .side file is built: one manual-case step at a time, each seen \
             to work, never the whole file at once.",
            json!({
                "side_path": {"type": "string"},
                "test_name": {"type": "string", "description": "The test (case), e.g. LOGIN-1 wrong password shows an error"},
                "command": {"type": "string"},
                "target": {"type": "string"},
                "value": {"type": "string"},
                "step": {"type": "integer", "description": "Insert as this step number (default: at the end)"},
                "url": {"type": "string", "description": "Base URL for a new .side file"},
            }),
            &["side_path", "test_name", "command"],
        ),
        tool(
            "side_update_step",
            "Replace step N of a test in a .side file. The new command is run in the microbrowser first and written \
             only if it worked.",
            json!({
                "side_path": {"type": "string"},
                "test_name": {"type": "string"},
                "step": {"type": "integer"},
                "command": {"type": "string"},
                "target": {"type": "string"},
                "value": {"type": "string"},
            }),
            &["side_path", "test_name", "step", "command"],
        ),
        tool(
            "side_remove_step",
            "Delete step N of a test in a .side file.",
            json!({
                "side_path": {"type": "string"},
                "test_name": {"type": "string"},
                "step": {"type": "integer"},
            }),
            &["side_path", "test_name", "step"],
        ),
        tool(
            "exec_js",
            "Run JavaScript in the Commonshell microbrowser's page and return its result (JSON), plus the page's URL and \
             title. The script is a function body (WebDriver execute): use return, arguments[0..] are args, a returned \
             promise is awaited. A single expression such as document.title is returned as is. Use it to read the page \
             (element text, attributes, counts) while working out a step.",
            json!({
                "script": {"type": "string", "description": "e.g. document.querySelector('#msg').textContent"},
                "args": {"type": "array", "description": "Arguments for the script"},
            }),
            &["script"],
        ),
        tool(
            "remote_browser",
            "Use a Chrome on any computer that runs the Commonshell Browser Link extension (end-to-end \
             encrypted, peer to peer), with the connection code from its popup. Actions: \
             start {code?, name?, timeout_secs?}: ask that browser for a run (code, else `browser`, else \
             COMMONSHELL_BROWSER_CODE), and the person there picks a tab and clicks Allow; then, in that tab: screenshot (returns the picture and saves a PNG), record_start {fps?, 1-10, \
             default 5}, record_stop (saves the video, MP4 on macOS, and returns its path), navigate {url}, info \
             (url and title); stop ends the run (finishing a recording). One run at a time; the person can end it \
             from the extension at any time.",
            json!({
                "action": {"type": "string", "enum": ["start", "screenshot", "record_start", "record_stop", "navigate", "info", "stop"]},
                "browser": {"type": "string", "description": "The browser's connection code (csb1.…), for start"},
                "args": {"type": "object", "description": "The action's arguments, e.g. {\"code\": \"csb1.…\", \"name\": \"Checkout bug\"}, {\"fps\": 5} or {\"url\": \"https://example.com\"}"},
            }),
            &["action"],
        ),
        tool(
            "notify_user",
            "Send the user a notification on their Mac and paired phone. Use it ONLY when the user asked to be \
notified (e.g. \"tell me when it's done\", \"ping me if the tests fail\"), when that moment comes. Don't use it to ask \
a question: questions and permission prompts notify the user by themselves.",
            json!({
                "message": {"type": "string", "description": "What happened, in one or two short sentences"},
                "title": {"type": "string", "description": "Optional; defaults to the session's name"},
            }),
            &["message"],
        ),
    ]
}

/// An exec result for the agent; a long return value is cut so it fits.
/// A step whose locator was the 3rd in a row to find nothing comes with a
/// screenshot file (`screenshot`, also under `result`): send the picture too.
fn with_miss_picture(mut v: Value) -> Value {
    if v.get("_image").is_some() {
        return v;
    }
    let file = v.get("screenshot").or_else(|| v.get("result").and_then(|r| r.get("screenshot"))).and_then(Value::as_str);
    if let (Some(png), Some(o)) = (file.and_then(cs_core::webtest::exec::miss_picture), v.as_object_mut()) {
        o.insert("_image".into(), json!({"data": png, "mimeType": "image/png"}));
    }
    v
}

fn exec_json(out: &cs_core::webtest::exec::ExecResult) -> Result<Value> {
    const MAX: usize = 20_000;
    let mut v = serde_json::to_value(out)?;
    if let Some(val) = v.get("value") {
        let text = val.to_string();
        if text.len() > MAX {
            let cut = text.char_indices().take_while(|(i, _)| *i < MAX).last().map_or(0, |(i, _)| i);
            v["value"] = json!(format!("{}… ({} bytes, cut)", &text[..cut], text.len()));
        }
    }
    Ok(v)
}

/// Ask the Commonshell app to notify the user (see the app's `notify`). Only
/// a session the app is running can, and only over its owner-only socket.
pub(crate) fn notify_user(title: Option<&str>, message: &str) -> Result<Value> {
    use std::io::{BufRead, BufReader, Write};
    let session = std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .context("notifications work only in sessions started in Commonshell")?;
    let mut stream = cs_core::platform::UnixStream::connect(cs_core::webtest::live_socket_path()?)
        .context("Commonshell isn't running, so it can't show a notification")?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
    let request = json!({"type": "notify", "session": session, "title": title, "message": message});
    writeln!(stream, "{request}")?;
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .context("Commonshell didn't answer")?;
    let reply: Value = serde_json::from_str(&line).context("Commonshell didn't answer")?;
    if reply["ok"] != true {
        bail!("not sent: {}", reply["error"].as_str().unwrap_or("refused"));
    }
    Ok(json!({"sent": true}))
}

#[cfg(test)]
mod tests {
    use cs_core::config::LlmMode;
    use cs_core::llm::{Backend, MockBackend};

    use super::*;

    fn plan_reply() -> Value {
        let t = |key: &str, deps: &[&str]| {
            json!({"key": key, "title": format!("Do {key}"), "description": "", "parent": "",
                   "depends_on": deps, "acceptance_criteria": [format!("{key} ok")], "estimate_minutes": 10})
        };
        json!({"tasks": [t("a", &[]), t("b", &["a"])]})
    }

    fn server(replies: Vec<Result<Value, String>>) -> McpServer {
        let router = Router::new(
            LlmMode::Hybrid,
            Some(Backend::Mock(MockBackend::new(replies))),
            None,
        );
        let mut s = McpServer::new(Store::open_in_memory().unwrap(), router);
        s.features = Some(Features::default());
        s.video = Some((false, std::path::PathBuf::new()));
        s
    }

    async fn rpc(s: &mut McpServer, method: &str, params: Value) -> Value {
        s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
            .await
            .unwrap()
    }

    async fn call(s: &mut McpServer, name: &str, args: Value) -> Value {
        rpc(s, "tools/call", json!({"name": name, "arguments": args})).await["result"].clone()
    }

    #[tokio::test]
    async fn initialize_negotiates_version() {
        let mut s = server(vec![]);
        let r = rpc(
            &mut s,
            "initialize",
            json!({"protocolVersion": "2025-03-26"}),
        )
        .await;
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "commonshell");
        let r = rpc(
            &mut s,
            "initialize",
            json!({"protocolVersion": "1999-01-01"}),
        )
        .await;
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    }

    #[tokio::test]
    async fn notifications_and_blank_lines_get_no_reply() {
        let mut s = server(vec![]);
        assert!(
            s.handle(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                .await
                .is_none()
        );
        assert!(s.handle_line("   ").await.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn memory_record_stores_episodes_offline() {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: only this test reads these variables.
        unsafe {
            std::env::set_var("CS_MEMORY_HOME", dir.path());
            // Teams (for the team learning below) live in the data directory.
            std::env::set_var("COMMONSHELL_HOME", dir.path());
            std::env::set_var("CS_USER_ID", "tester");
            // Nothing listens here: the graph is "down".
            std::env::set_var("GRAPHITI_MCP_URL", "http://127.0.0.1:9/mcp");
        }
        let mut s = server(vec![]);
        let r = call(
            &mut s,
            "memory_record",
            json!({"text": "use rustfmt on touched files", "kind": "worked", "space": "team"}),
        )
        .await;
        assert_eq!(r["isError"], false, "{r}");
        let v = &r["structuredContent"];
        assert_eq!(v["episode"]["space"], "team");
        assert_eq!(v["episode"]["author"], "tester");
        // The memory graph is off by default: learnings stay in the local ledger.
        assert!(v["graph"].as_str().unwrap().contains("local ledger"), "{v}");
        let bad = call(
            &mut s,
            "memory_record",
            json!({"text": "x", "kind": "note", "space": "public"}),
        )
        .await;
        assert_eq!(bad["isError"], true);
        let ledger = cs_memory::Ledger::open(&dir.path().join("ledger.db")).unwrap();
        assert_eq!(ledger.count(Some(cs_memory::Space::Team)).unwrap(), 1);

        // `content` is taken for `text`, the name agents guess.
        let guessed = call(&mut s, "memory_record", json!({"content": "ran tests with nextest", "kind": "worked"})).await;
        assert_eq!(guessed["isError"], false, "{guessed}");
        assert_eq!(guessed["structuredContent"]["episode"]["text"], "ran tests with nextest");

        // A failure is only stored with its reason.
        let no_why = call(
            &mut s,
            "memory_record",
            json!({"text": "cargo fmt on cs-core", "kind": "failed"}),
        )
        .await;
        assert_eq!(no_why["isError"], true, "{no_why}");
        let failed = call(
            &mut s,
            "memory_record",
            json!({"text": "cargo fmt on cs-core", "kind": "failed", "why": "it reformats 40 files",
                   "instead": "rustfmt the touched files"}),
        )
        .await;
        assert_eq!(failed["isError"], false, "{failed}");
        assert_eq!(
            failed["structuredContent"]["episode"]["why"],
            "it reformats 40 files"
        );
        assert_eq!(
            failed["structuredContent"]["episode"]["instead"],
            "rustfmt the touched files"
        );
        assert_eq!(ledger.count(Some(cs_memory::Space::Private)).unwrap(), 2);

        // Picking up a task like it brings that failure along, with its reason.
        let goal = s.store.create_goal("Tidy formatting", "", &GoalContext::default()).unwrap();
        s.store
            .insert_tasks(
                &goal.id,
                &[cs_core::store::NewTask {
                    key: "fmt".into(),
                    parent_key: None,
                    title: "Format the cs-core crate".into(),
                    description: "Run the formatter over cs-core".into(),
                    depends_on: Vec::new(),
                    criteria: Vec::new(),
                    estimate_minutes: None,
                }],
            )
            .unwrap();
        let next = call(&mut s, "get_next_task", json!({})).await;
        let learnings = next["structuredContent"]["learnings"].to_string();
        assert!(
            learnings.contains("cargo fmt on cs-core. Why it failed: it reformats 40 files"),
            "{next}"
        );
    }

    #[tokio::test]
    async fn features_turned_off_hide_and_refuse_their_tools() {
        let mut s = server(vec![]);
        let mut f = Features::default();
        f.set(Feature::Goals, false);
        f.set(Feature::Library, false);
        s.features = Some(f);
        let r = rpc(&mut s, "tools/list", json!({})).await;
        let names: Vec<_> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "run_web_test",
                "memory_record",
                "memory_search",
                "memory_delete",
                "prior_work",
                "exec_step",
                "exec_test",
                "page_snapshot",
                "page_find",
                "page_screenshot",
                "side_read",
                "side_add_step",
                "side_update_step",
                "side_remove_step",
                "exec_js",
                "remote_browser",
                "notify_user"
            ]
        );
        let r = call(&mut s, "list_goals", json!({})).await;
        assert_eq!(r["isError"], true);
        assert!(
            r["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("cs agent on goals")
        );
        let r = rpc(&mut s, "initialize", json!({})).await;
        assert_eq!(r["result"]["instructions"], "");
    }

    #[tokio::test]
    async fn lists_tools() {
        let mut s = server(vec![]);
        let r = rpc(&mut s, "tools/list", json!({})).await;
        let names: Vec<_> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "create_goal",
                "plan_goal",
                "list_goals",
                "get_next_task",
                "get_task",
                "set_task_status",
                "complete_task",
                "add_pattern",
                "run_web_test",
                "search_patterns",
                "memory_record",
                "memory_search",
                "memory_delete",
                "prior_work",
                "library_search",
                "library_read",
                "library_list",
                "exec_step",
                "exec_test",
                "page_snapshot",
                "page_find",
                "page_screenshot",
                "side_read",
                "side_add_step",
                "side_update_step",
                "side_remove_step",
                "exec_js",
                "remote_browser",
                "notify_user"
            ]
        );
        // Only the memory tools are loaded up front; the rest wait for tool search.
        let loaded: Vec<_> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["_meta"]["anthropic/alwaysLoad"] != false)
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(loaded, ["memory_record", "memory_search"]);
    }

    #[tokio::test]
    async fn video_tools_only_with_the_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = server(vec![]);
        let names = |r: &Value| -> Vec<String> {
            r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
        };
        let r = rpc(&mut s, "tools/list", json!({})).await;
        assert!(!names(&r).iter().any(|n| n.starts_with("video_")));
        let r = call(&mut s, "video_list_projects", json!({})).await;
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("isn't installed"), "{r}");

        s.video = Some((true, dir.path().to_path_buf()));
        let r = rpc(&mut s, "tools/list", json!({})).await;
        let video: Vec<_> = names(&r).into_iter().filter(|n| n.starts_with("video_")).collect();
        assert_eq!(video.len(), 14, "{video:?}");
        let r = call(&mut s, "video_create_project", json!({"name": "Demo"})).await;
        assert_eq!(r["isError"], false, "{r}");
        assert_eq!(r["structuredContent"]["name"], "Demo");
        let r = call(&mut s, "video_list_projects", json!({})).await;
        assert_eq!(r["structuredContent"]["projects"][0]["name"], "Demo");
        let r = call(&mut s, "video_delete_project", json!({"project": "Demo", "confirm": false})).await;
        assert_eq!(r["isError"], true);
        assert!(rpc(&mut s, "tools/call", json!({"name": "video_nope"})).await["error"]["code"] == -32602);
    }

    #[tokio::test]
    async fn full_flow() {
        let mut s = server(vec![Ok(plan_reply())]);
        let r = call(
            &mut s,
            "create_goal",
            json!({"title": "Ship", "plan": true}),
        )
        .await;
        assert_eq!(r["isError"], false, "{r}");
        let out = &r["structuredContent"];
        assert_eq!(out["backend"], "local");
        assert_eq!(out["tasks"].as_array().unwrap().len(), 2);

        let next = call(&mut s, "get_next_task", json!({})).await;
        let a = next["structuredContent"]["tasks"][0].clone();
        assert_eq!(a["title"], "Do a");

        let done = call(
            &mut s,
            "complete_task",
            json!({"task_id": a["id"], "result": "pass"}),
        )
        .await;
        let b = done["structuredContent"]["next"][0].clone();
        assert_eq!(b["title"], "Do b");
        assert_eq!(done["structuredContent"]["goal_closed"], false);

        let done = call(
            &mut s,
            "complete_task",
            json!({"task_id": b["id"], "result": "pass", "notes": "ok"}),
        )
        .await;
        assert_eq!(done["structuredContent"]["goal_closed"], true);
        assert_eq!(done["structuredContent"]["next"], json!([]));
    }

    #[tokio::test]
    async fn fail_keeps_task_open() {
        let mut s = server(vec![Ok(plan_reply())]);
        call(
            &mut s,
            "create_goal",
            json!({"title": "Ship", "plan": true}),
        )
        .await;
        let a =
            call(&mut s, "get_next_task", json!({})).await["structuredContent"]["tasks"][0]["id"]
                .clone();
        let r = call(
            &mut s,
            "complete_task",
            json!({"task_id": a, "result": "fail", "notes": "broken"}),
        )
        .await;
        assert_eq!(r["structuredContent"]["attempt_number"], 1);
        assert_eq!(r["structuredContent"]["task"]["status"], "todo");
    }

    #[tokio::test]
    async fn patterns_round_trip() {
        let mut s = server(vec![]);
        let r = call(&mut s, "add_pattern", json!({"trigger": "testing pages on shop.example.com",
            "guidance": "wait for #app[data-ready]", "scope": "site", "scope_value": "shop.example.com"})).await;
        assert_eq!(r["structuredContent"]["change"], "added", "{r}");
        let hits = call(
            &mut s,
            "search_patterns",
            json!({"query": "write tests for the cart on shop.example.com"}),
        )
        .await;
        assert_eq!(
            hits["structuredContent"]["patterns"][0]["pattern"]["guidance"],
            "wait for #app[data-ready]"
        );
        let none = call(
            &mut s,
            "search_patterns",
            json!({"query": "write tests for the cart page"}),
        )
        .await;
        assert_eq!(
            none["structuredContent"]["patterns"],
            json!([]),
            "site pattern must not match other sites"
        );
        let bad = call(
            &mut s,
            "add_pattern",
            json!({"trigger": "x", "guidance": "y", "scope": "repo"}),
        )
        .await;
        assert_eq!(bad["isError"], true);
    }

    #[tokio::test]
    async fn errors() {
        let mut s = server(vec![]);
        assert_eq!(
            rpc(&mut s, "bogus/method", json!({})).await["error"]["code"],
            -32601
        );
        assert_eq!(
            rpc(&mut s, "tools/call", json!({"name": "nope"})).await["error"]["code"],
            -32602
        );
        let r = call(
            &mut s,
            "complete_task",
            json!({"task_id": "zzzzzz", "result": "pass"}),
        )
        .await;
        assert_eq!(r["isError"], true);
        let r = call(&mut s, "create_goal", json!({})).await;
        assert_eq!(r["isError"], true);
        let r = call(&mut s, "get_next_task", json!({"count": 0})).await;
        assert_eq!(r["isError"], true);
        // run_web_test checks the target before it touches anything.
        for (args, says) in [
            (json!({"url": "http://127.0.0.1:9/", "target": "firefox"}), "unknown target"),
            (json!({"url": "http://127.0.0.1:9/", "target": "headless", "remote_browser": "x"}), "--browser is for phones"),
            (json!({"url": "http://127.0.0.1:9/", "device": "Pixel"}), "is for phones"),
            (json!({"url": "http://127.0.0.1:9/", "target": "headless", "shared_browser": true}), "--shared-browser"),
        ] {
            let r = call(&mut s, "run_web_test", args).await;
            assert_eq!(r["isError"], true);
            let text = r["content"][0]["text"].as_str().unwrap();
            assert!(text.contains(says), "{text}");
        }

        let line = s.handle_line("{not json").await.unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            (v["error"]["code"].clone(), v["id"].clone()),
            (json!(-32700), Value::Null)
        );
    }
}
