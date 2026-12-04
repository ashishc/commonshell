//! The LLM used to summarise a session into episodes: the same provider,
//! model and key that Graphiti uses for extraction (from `.env`). Anthropic's
//! Messages API, or any OpenAI-compatible chat endpoint (OpenAI, Groq, Gemini,
//! a local Ollama).

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::config::LlmConfig;
use crate::{Config, net};

pub fn complete(cfg: &Config, system: &str, user: &str) -> Result<String> {
    let http = net::client(cfg.llm_timeout)?;
    let llm = &cfg.llm;
    net::with_retry("summary llm", || match llm.provider.as_str() {
        "anthropic" => anthropic(&http, llm, system, user),
        _ => openai_compatible(&http, llm, system, user),
    })
}

/// Whether session summaries can run: an API key in `.env`, or the person's
/// own Claude Code login (see [`claude_cli`]).
pub fn available(cfg: &Config) -> bool {
    cfg.llm.api_key.is_some() || claude_bin().is_some()
}

/// What Claude Code runs a summary on when no summary API is configured.
#[derive(Clone)]
pub enum Login {
    /// Whatever the person's Claude Code is signed in with.
    Own,
    /// An Anthropic API key: work for a paired agent's task, billed as the task is.
    Key(cs_core::secrets::ApiKey),
}

/// What to summarise work done in `cwd` on. `None` for an agent's task billed
/// to an API key when there is none here: it never falls back to the login.
pub fn login_for(cwd: &std::path::Path) -> Option<Login> {
    match cs_core::config::data_dir() {
        Ok(dir) if agent_task_on_key(&dir, cwd) => cs_core::secrets::api_key().map(|(k, _)| Login::Key(k)),
        _ => Some(Login::Own),
    }
}

/// Whether `cwd` is the folder of a paired agent's task (`cs_session::tasks`)
/// that isn't set to run on the person's own login.
fn agent_task_on_key(data_dir: &std::path::Path, cwd: &std::path::Path) -> bool {
    if !cwd.starts_with(data_dir.join("agents").join("work")) {
        return false;
    }
    let saved: Value = std::fs::read(data_dir.join("sessions.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    saved["settings"]["agent_tasks"]["billing"] != "claude_login"
}

/// The summary model: the configured API, else Claude Code itself.
pub fn summarise(cfg: &Config, login: &Login, system: &str, user: &str) -> Result<String> {
    if cfg.llm.api_key.is_some() {
        return complete(cfg, system, user);
    }
    let model = summary_model();
    let (text, usage) = claude_cli(&model, login, system, user, cfg.llm_timeout.max(std::time::Duration::from_secs(180)))?;
    crate::tokens::log_summary_usage(cfg, &model, &usage);
    Ok(text)
}

/// The model summaries run on with the Claude login: `CS_SUMMARY_MODEL`, else Haiku
/// (the job is short extraction from a condensed transcript).
pub fn summary_model() -> String {
    std::env::var("CS_SUMMARY_MODEL")
        .ok()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "haiku".into())
}

/// `claude`: `CS_CLAUDE_BIN`, else on PATH, else where Anthropic's installer, Homebrew or Amazon's toolbox put it.
pub fn claude_bin() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("CS_CLAUDE_BIN").map(std::path::PathBuf::from) {
        return p.is_file().then_some(p);
    }
    if let Some(p) = std::env::var_os("PATH").and_then(|p| cs_core::platform::find_program("claude", &p)) {
        return Some(p);
    }
    let home = std::env::home_dir().unwrap_or_default();
    let exe = std::env::consts::EXE_SUFFIX;
    std::iter::empty()
        .chain([".local/bin", ".claude/local", ".toolbox/bin"].map(|d| home.join(d).join(format!("claude{exe}"))))
        .chain(["/opt/homebrew/bin/claude", "/usr/local/bin/claude"].map(std::path::PathBuf::from))
        .find(|p| p.is_file())
}

/// One answer from Claude Code, with the person's own login or `login`'s key: no tools, no MCP
/// servers, no settings (so none of Commonshell's hooks run inside it), and no
/// transcript kept. Returns the answer and the request's token usage.
pub fn claude_cli(model: &str, login: &Login, system: &str, user: &str, timeout: std::time::Duration) -> Result<(String, Value)> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let bin = claude_bin().context("Claude Code is not installed")?;
    let mut cmd = Command::new(bin);
    cs_core::platform::no_window(&mut cmd);
    cmd.args(["-p", "--model", model, "--no-session-persistence", "--strict-mcp-config", "--tools", ""])
        .args(["--setting-sources", "", "--system-prompt", system, "--output-format", "json"])
        .current_dir(std::env::temp_dir())
        .env(crate::hooks::HOOKS_OFF, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Login::Key(key) = login {
        cmd.env("ANTHROPIC_API_KEY", key.expose());
    }
    // A child of a Claude Code session would otherwise act as one. A login the
    // person set up themselves in CLAUDE_CODE_OAUTH_TOKEN is left for their own
    // Claude Code to use; Commonshell never reads it.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy().to_string();
        if k == "CLAUDECODE" || (k.starts_with("CLAUDE_CODE_") && k != "CLAUDE_CODE_OAUTH_TOKEN") {
            cmd.env_remove(k);
        }
    }
    let mut child = cmd.spawn().context("start claude")?;
    let mut stdin = child.stdin.take().context("claude stdin")?;
    let input = user.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = match rx.recv_timeout(timeout) {
        Ok(out) => out?,
        Err(_) => {
            cs_core::platform::kill_pid(pid);
            bail!("claude did not answer within {}s", timeout.as_secs());
        }
    };
    let _ = writer.join();
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // `--output-format json`: one object with the answer and its usage (a plain
    // answer from a stand-in binary is taken as is).
    let (text, usage) = match serde_json::from_str::<Value>(&raw) {
        Ok(v) if v.get("result").is_some() => (
            v["result"].as_str().unwrap_or_default().trim().to_string(),
            v["usage"].clone(),
        ),
        _ => (raw, Value::Null),
    };
    if !out.status.success() || text.is_empty() {
        let err: String = String::from_utf8_lossy(&out.stderr).chars().take(300).collect();
        bail!("claude failed: {} {err}", out.status);
    }
    Ok((text, usage))
}

fn key(llm: &LlmConfig) -> Result<&str> {
    llm.api_key.as_deref().context("LLM_API_KEY is not set")
}

/// The stack reaches services on this Mac as `host.docker.internal`; from
/// here they are on localhost.
fn host_url(url: &str) -> String {
    url.replace("host.docker.internal", "127.0.0.1")
}

fn anthropic(
    http: &reqwest::blocking::Client,
    llm: &LlmConfig,
    system: &str,
    user: &str,
) -> Result<String> {
    let base = host_url(
        llm.base_url
            .as_deref()
            .unwrap_or("https://api.anthropic.com"),
    );
    let resp = http
        .post(format!("{}/v1/messages", base.trim_end_matches('/')))
        .header("x-api-key", key(llm)?)
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": llm.model,
            "max_tokens": 2000,
            "system": system,
            "messages": [{"role": "user", "content": user}],
        }))
        .send()
        .context("LLM unreachable")?;
    let v: Value = net::check(resp, "LLM")?.json()?;
    let text: String = v["content"]
        .as_array()
        .map(|blocks| blocks.iter().filter_map(|b| b["text"].as_str()).collect())
        .unwrap_or_default();
    if text.is_empty() {
        bail!("LLM returned no text");
    }
    Ok(text)
}

fn default_base(provider: &str) -> &'static str {
    match provider {
        "groq" => "https://api.groq.com/openai/v1",
        "gemini" => "https://generativelanguage.googleapis.com/v1beta/openai",
        _ => "https://api.openai.com/v1",
    }
}

fn openai_compatible(
    http: &reqwest::blocking::Client,
    llm: &LlmConfig,
    system: &str,
    user: &str,
) -> Result<String> {
    let base = host_url(
        llm.base_url
            .as_deref()
            .unwrap_or(default_base(&llm.provider)),
    );
    let resp = http
        .post(format!("{}/chat/completions", base.trim_end_matches('/')))
        .bearer_auth(key(llm)?)
        .json(&json!({
            "model": llm.model,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        }))
        .send()
        .context("LLM unreachable")?;
    let v: Value = net::check(resp, "LLM")?.json()?;
    v["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("LLM returned no text"))
}

/// The JSON object in a model reply (models may wrap it in prose, fences or
/// a `<think>` block).
pub fn extract_json(reply: &str) -> Result<Value> {
    let reply = match reply.rfind("</think>") {
        Some(i) => &reply[i + 8..],
        None => reply,
    };
    // The first complete object; models sometimes add more after it.
    let start = reply.find('{').context("no JSON object in reply")?;
    serde_json::Deserializer::from_str(&reply[start..])
        .into_iter::<Value>()
        .next()
        .context("no JSON object in reply")?
        .context("bad JSON in reply")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_found_in_wrapped_replies() {
        let r = "<think>{nope}</think>Here:\n```json\n{\"episodes\": []}\n```";
        assert_eq!(extract_json(r).unwrap(), json!({"episodes": []}));
        assert!(extract_json("nothing").is_err());
        let two = "{\"episodes\": [{\"kind\": \"worked\", \"text\": \"x\"}]}\n{\"episodes\": []}";
        assert_eq!(extract_json(two).unwrap()["episodes"][0]["text"], "x");
    }

    #[test]
    fn agents_tasks_are_summarised_on_the_key_unless_the_login_was_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let task = dir.path().join("agents/work/t1");
        // Nothing saved yet: the default is the key.
        assert!(agent_task_on_key(dir.path(), &task));
        assert!(!agent_task_on_key(dir.path(), std::path::Path::new("/proj")));
        let save = |billing: &str| {
            let state = json!({"settings": {"agent_tasks": {"billing": billing}}});
            std::fs::write(dir.path().join("sessions.json"), state.to_string()).unwrap();
        };
        save("claude_login");
        assert!(!agent_task_on_key(dir.path(), &task));
        save("api_key");
        assert!(agent_task_on_key(dir.path(), &task));
    }

    #[test]
    fn docker_hostnames_map_to_localhost() {
        assert_eq!(
            host_url("http://host.docker.internal:11434/v1"),
            "http://127.0.0.1:11434/v1"
        );
    }
}
