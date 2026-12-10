//! `cs-muse mcp`: a Model Context Protocol server on stdin/stdout
//! (newline-delimited JSON-RPC 2.0), so an agent can hand the paired Mac
//! tasks as tool calls. Underneath it is the same P2P link as the CLI.
//! Nothing is served on the network: the agent starts this as a subprocess.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::Link;

const DEFAULT_WAIT: u64 = 600;

fn tools() -> Value {
    let task = json!({
        "title": {"type": "string", "description": "Short name for the task; the Mac shows it as the tab title."},
        "prompt": {"type": "string", "description": "What to do, as you'd ask a coding agent."},
        "context": {"type": "string", "description": "Optional background: relevant facts, files' contents, constraints."},
        "continue_task": {"type": "string", "description": "Optional: the id of an earlier task of yours to follow up. The prompt then goes into that task's existing session on the Mac (same agent, tab and conversation, so it remembers that task's work) instead of a new one; title may be left out. The reply has a new task id."},
        "agent": {"type": "string", "enum": ["auto", "claude", "antigravity"], "description": "Who does a new task. auto (default): Claude, and Antigravity takes over if Claude's usage limit is used up. claude or antigravity: that one only. Ignored with continue_task, which stays with its task's agent."}
    });
    let mut run = task.clone();
    run["approve"] = json!({"type": "boolean", "description": "Allow the task's permission prompts yourself while waiting, instead of the user tapping Allow on the Mac (default true). The Mac lets you only if the user granted it, and never for risky or blocked commands: those still wait for the user, and the result says so."});
    run["timeout_seconds"] = json!({"type": "integer", "description": format!("How long to wait for the result (default {DEFAULT_WAIT}). The task keeps running after that; check it with commonshell_task_status.")});
    json!([
        {
            "name": "commonshell_run_task",
            "description": "Run a task on the user's Mac with Commonshell (Claude Code, or Antigravity when chosen or when Claude hits its usage limit) and wait for the result. Permission prompts on the Mac are allowed by you (approve) where the user granted it, and otherwise wait for the user. A new task needs a title; set continue_task to follow up an earlier task in its same session.",
            "inputSchema": {"type": "object", "properties": run, "required": ["prompt"]}
        },
        {
            "name": "commonshell_submit_task",
            "description": "Start a task on the user's Mac with Commonshell without waiting; returns its task id.",
            "inputSchema": {"type": "object", "properties": task, "required": ["prompt"]}
        },
        {
            "name": "commonshell_task_status",
            "description": "A task's status (running, waiting for approval on the Mac, done, failed, closed) and its result once done.",
            "inputSchema": {"type": "object", "properties": {"task": {"type": "string"}}, "required": ["task"]}
        },
        {
            "name": "commonshell_close_task",
            "description": "Close one of your tasks on the Mac once YOU have decided its work is done: its tab closes and the agent there stops. The Mac never does this on its own. Tasks chained with continue_task share one session (or two if Antigravity took over from Claude), so closing any of them closes the whole chain; only close when the chain is finished. Only works on tasks you submitted. A task still working on a turn is refused unless force is true, which stops that turn first.",
            "inputSchema": {"type": "object", "properties": {
                "task": {"type": "string"},
                "force": {"type": "boolean", "description": "Stop a turn still in progress, then close. Default false."}
            }, "required": ["task"]}
        },
        {
            "name": "commonshell_answer_prompt",
            "description": "Answer, once, a permission prompt one of your tasks is waiting on (commonshell_task_status shows it as waiting_for, with its request_id and input), for the user. Read what it asks first. Works only if the user granted it on the Mac; the Mac refuses risky and blocked commands, which keep waiting for the user.",
            "inputSchema": {"type": "object", "properties": {
                "task": {"type": "string"},
                "decision": {"type": "string", "enum": ["allow", "deny"]},
                "request_id": {"type": "string", "description": "The prompt's request_id; default: the open one."},
                "input_sha256": {"type": "string", "description": "The prompt's input_sha256 from waiting_for: the Mac refuses the answer if the prompt changed since."}
            }, "required": ["task", "decision"]}
        },
        {
            "name": "commonshell_list_tasks",
            "description": "The tasks this agent submitted, with their status.",
            "inputSchema": {"type": "object", "properties": {}}
        }
    ])
}

pub async fn serve(home: PathBuf) -> Result<()> {
    let mut link: Option<Link> = None;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg, &home, &mut link).await,
            Err(e) => Some(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}),
            ),
        };
        if let Some(reply) = reply {
            out.write_all(format!("{reply}\n").as_bytes()).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

/// The reply to one message; `None` for notifications.
async fn handle(msg: &Value, home: &Path, link: &mut Option<Link>) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "commonshell-muse", "version": env!("CARGO_PKG_VERSION")}
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call(&msg["params"], home, link).await),
        _ => Err(json!({"code": -32601, "message": format!("unknown method {method}")})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}

/// A tool's result: its text, or the error as a tool error the model can read.
async fn call(params: &Value, home: &Path, link: &mut Option<Link>) -> Value {
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let ran = async {
        if link.is_none() {
            crate::pair_from_env(home).await?;
            *link = Some(Link::open(home).await?);
        }
        let link = link.as_mut().expect("just opened");
        let mut task = json!({"prompt": args["prompt"], "context": args["context"].as_str().unwrap_or_default()});
        if args["title"].is_string() {
            task["title"] = args["title"].clone();
        }
        // Checked only by the tools that start a task.
        let command = match args["continue_task"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
            Some(parent) => {
                task["task"] = json!(parent);
                Ok("continue")
            }
            None if args["title"].as_str().is_none_or(|t| t.trim().is_empty()) => Err(anyhow::anyhow!(
                "a new task needs a `title` (or set `continue_task` to follow up an earlier task)"
            )),
            None => {
                if let Some(agent) = args["agent"].as_str() {
                    task["agent"] = json!(agent);
                }
                Ok("submit")
            }
        };
        match params["name"].as_str().unwrap_or_default() {
            "commonshell_run_task" => {
                let wanted = args["agent"].as_str();
                let submitted = link.call(command?, task).await?;
                let id = submitted["task"].as_str().unwrap_or_default().to_string();
                let wait = args["timeout_seconds"].as_u64().unwrap_or(DEFAULT_WAIT);
                let approve = args["approve"].as_bool().unwrap_or(true);
                let status = link.wait(&id, Duration::from_secs(wait), approve).await?;
                Ok(match (status["status"].as_str(), status["result"].as_str()) {
                    (Some("done"), Some(result)) => {
                        let mut notes = Vec::new();
                        if wanted == Some("antigravity") && submitted["agent"] != "antigravity" {
                            notes.push(format!(
                                "Commonshell on {} is too old to choose an agent: Claude ran this task.",
                                link.mac.name
                            ));
                        }
                        if let Some(note) = crate::fallback_note(&status) {
                            notes.push(note);
                        }
                        if notes.is_empty() {
                            result.to_string()
                        } else {
                            format!("{result}\n\n[{}]", notes.join(" "))
                        }
                    }
                    _ => serde_json::to_string_pretty(&status)?,
                })
            }
            "commonshell_submit_task" => Ok(serde_json::to_string_pretty(&link.call(command?, task).await?)?),
            "commonshell_task_status" => {
                Ok(serde_json::to_string_pretty(&link.call("status", json!({"task": args["task"]})).await?)?)
            }
            "commonshell_close_task" => {
                let close = json!({"task": args["task"], "force": args["force"].as_bool().unwrap_or(false)});
                Ok(serde_json::to_string_pretty(&link.call("close", close).await?)?)
            }
            "commonshell_answer_prompt" => {
                let decision = args["decision"].as_str().unwrap_or_default();
                let task = args["task"].as_str().unwrap_or_default();
                let answer = crate::answer_args(task, decision, args["request_id"].as_str(), args["input_sha256"].as_str());
                Ok(serde_json::to_string_pretty(&link.call("answer_prompt", answer).await?)?)
            }
            "commonshell_list_tasks" => Ok(serde_json::to_string_pretty(&link.call("tasks", json!({})).await?)?),
            other => anyhow::bail!("unknown tool {other}"),
        }
    };
    match ran.await {
        Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
        Err(e) => json!({"content": [{"type": "text", "text": format!("{e:#}")}], "isError": true}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_tool_offers_only_allow_or_deny_once() {
        let tools = tools();
        let answer = tools
            .as_array()
            .or_else(|| tools["tools"].as_array())
            .unwrap()
            .iter()
            .find(|t| t["name"] == "commonshell_answer_prompt")
            .expect("commonshell_answer_prompt is offered");
        let props = &answer["inputSchema"]["properties"];
        assert_eq!(props["decision"]["enum"], json!(["allow", "deny"]));
        assert!(props["input_sha256"].is_object(), "{answer}");
        assert_eq!(answer["inputSchema"]["required"], json!(["task", "decision"]));
    }
}
