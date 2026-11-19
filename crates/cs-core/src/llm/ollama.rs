//! Local model via Ollama's `/api/chat` with schema-constrained output.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::json;

use super::{JsonRequest, Reply, parse_json_text};

const NUM_CTX: u32 = 16384;

#[derive(Debug)]
pub struct OllamaClient {
    http: reqwest::Client,
    host: String,
    model: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    message: ChatMessage,
    prompt_eval_count: Option<u64>,
    eval_count: Option<u64>,
}

#[derive(Deserialize)]
struct ChatMessage {
    content: String,
}

impl OllamaClient {
    pub fn new(host: &str, model: &str) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self { http, host: host.trim_end_matches('/').to_string(), model: model.to_string() })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// True if the server is up and the model has been pulled.
    pub async fn is_ready(&self) -> bool {
        #[derive(Deserialize)]
        struct Tags {
            models: Vec<Tag>,
        }
        #[derive(Deserialize)]
        struct Tag {
            name: String,
        }
        let Ok(resp) = self.http.get(format!("{}/api/tags", self.host)).timeout(Duration::from_secs(3)).send().await
        else {
            return false;
        };
        resp.json::<Tags>().await.is_ok_and(|t| t.models.iter().any(|m| m.name == self.model))
    }

    pub(super) async fn complete_json(&self, req: &JsonRequest) -> Result<Reply> {
        let body = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": req.system},
                {"role": "user", "content": req.user},
            ],
            "stream": false,
            "think": false,
            "format": req.schema,
            // Ollama's default context is small and silently truncates long prompts.
            "options": {"temperature": 0, "num_predict": req.max_tokens, "num_ctx": NUM_CTX},
        });
        let resp = self
            .http
            .post(format!("{}/api/chat", self.host))
            .json(&body)
            .send()
            .await
            .with_context(|| format!("cannot reach Ollama at {} (is it running?)", self.host))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("Ollama returned {status}: {}", text.chars().take(300).collect::<String>());
        }
        let chat: ChatResponse = resp.json().await.context("unexpected Ollama response")?;
        Ok(Reply {
            value: parse_json_text(&chat.message.content)?,
            model: self.model.clone(),
            input_tokens: chat.prompt_eval_count,
            output_tokens: chat.eval_count,
        })
    }
}
