//! Claude via the Messages API (raw HTTP: there is no official Rust SDK).
//! Structured output uses `output_config.format` with a JSON schema.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{JsonRequest, Purpose, Reply, parse_json_text};
use crate::secrets::ApiKey;

const API_URL: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2026-10-21";
/// Server-side refusal fallback (`fallbacks: "default"`).
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
const MAX_RETRIES: u32 = 2;

pub struct ClaudeClient {
    http: reqwest::Client,
    key: ApiKey,
    model: String,
    fast_model: String,
}

impl std::fmt::Debug for ClaudeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeClient").field("model", &self.model).field("fast_model", &self.fast_model).finish()
    }
}

#[derive(Deserialize)]
struct MessageResponse {
    model: String,
    content: Vec<Value>,
    stop_reason: Option<String>,
    stop_details: Option<Value>,
    usage: Usage,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
}

/// Images first, then the text, as the API recommends.
fn content(req: &JsonRequest) -> Value {
    if req.images.is_empty() {
        return json!(req.user);
    }
    use base64::Engine;
    let mut blocks: Vec<Value> = req
        .images
        .iter()
        .map(|png| {
            json!({"type": "image", "source": {"type": "base64", "media_type": "image/png",
                    "data": base64::engine::general_purpose::STANDARD.encode(png)}})
        })
        .collect();
    blocks.push(json!({"type": "text", "text": req.user}));
    json!(blocks)
}

impl ClaudeClient {
    pub fn new(key: ApiKey, model: &str, fast_model: &str) -> Result<Self> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(600)).build()?;
        Ok(Self { http, key, model: model.to_string(), fast_model: fast_model.to_string() })
    }

    fn model_and_effort(&self, purpose: Purpose) -> (&str, &'static str) {
        match purpose {
            Purpose::Plan | Purpose::TestPlan | Purpose::VisualCheck => (&self.model, "medium"),
            Purpose::Reflect => (&self.fast_model, "medium"),
            Purpose::Classify | Purpose::Summarize => (&self.fast_model, "low"),
        }
    }

    pub(super) async fn complete_json(&self, req: &JsonRequest) -> Result<Reply> {
        let (model, effort) = self.model_and_effort(req.purpose);
        let mut body = json!({
            "model": model,
            "max_tokens": req.max_tokens,
            "system": req.system,
            "messages": [{"role": "user", "content": content(req)}],
            "output_config": {
                "effort": effort,
                "format": {"type": "json_schema", "schema": req.schema},
            },
        });
        // Haiku has no server-side refusal fallback.
        let fallback = !model.contains("haiku");
        if fallback {
            body["fallbacks"] = json!("default");
        }

        let mut attempt = 0;
        let resp = loop {
            let mut builder = self
                .http
                .post(API_URL)
                .header("x-api-key", self.key.expose())
                .header("anthropic-version", API_VERSION)
                .json(&body);
            if fallback {
                builder = builder.header("anthropic-beta", FALLBACK_BETA);
            }
            let resp = builder.send().await.context("cannot reach the Claude API")?;
            let status = resp.status();
            let retryable = status.as_u16() == 429 || status.is_server_error();
            if retryable && attempt < MAX_RETRIES {
                let wait = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(2u64.pow(attempt + 1));
                tokio::time::sleep(Duration::from_secs(wait.min(30))).await;
                attempt += 1;
                continue;
            }
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                let msg = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().map(String::from))
                    .unwrap_or(text);
                bail!("Claude API returned {status}: {msg}");
            }
            break resp;
        };

        let msg: MessageResponse = resp.json().await.context("unexpected Claude API response")?;
        match msg.stop_reason.as_deref() {
            Some("refusal") => {
                let category = msg.stop_details.as_ref().and_then(|d| d["category"].as_str()).unwrap_or("unspecified");
                bail!("Claude declined the request (category: {category})");
            }
            Some("max_tokens") => bail!("Claude hit max_tokens ({}) before finishing", req.max_tokens),
            _ => {}
        }
        let text: String =
            msg.content.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
        Ok(Reply {
            value: parse_json_text(&text)?,
            model: msg.model,
            input_tokens: Some(msg.usage.input_tokens),
            output_tokens: Some(msg.usage.output_tokens),
        })
    }
}
