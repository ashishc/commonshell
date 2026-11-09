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
    fn docker_hostnames_map_to_localhost() {
        assert_eq!(
            host_url("http://host.docker.internal:11434/v1"),
            "http://127.0.0.1:11434/v1"
        );
    }
}
