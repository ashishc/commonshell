//! LLM access with hybrid routing between a local model (Ollama) and Claude.
//!
//! Every call asks for JSON matching a schema. The router tries backends in
//! an order chosen per [`Purpose`]; output that fails to parse or fails the
//! caller's validation escalates to the next backend. Each attempt is logged
//! in `llm_calls`, and a purpose whose local success rate drops too low is
//! sent to Claude first (with periodic probes so the local model can recover).

mod claude;
mod ollama;

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use claude::ClaudeClient;
pub use ollama::OllamaClient;

use crate::config::{LlmConfig, LlmMode};
use crate::secrets;
use crate::store::{LlmCall, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Goal -> task breakdown.
    Plan,
    /// Episode -> learned patterns (step 3).
    Reflect,
    /// Short labels: difficulty, intent, routing hints.
    Classify,
    /// Logs and episodes -> short history text.
    Summarize,
    /// Natural-language check -> `.side` test commands (step 4).
    TestPlan,
    /// Screenshot judgement; needs vision (step 4).
    VisualCheck,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Reflect => "reflect",
            Self::Classify => "classify",
            Self::Summarize => "summarize",
            Self::TestPlan => "test_plan",
            Self::VisualCheck => "visual_check",
        }
    }
}

/// Starting preference per purpose in hybrid mode. Learned success rates can
/// override `PreferLocal` at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    PreferLocal,
    PreferClaude,
    ClaudeOnly,
}

/// Defaults from benchmarking qwen3:30b-a3b on an M1 Pro (see docs/local-llm.md).
pub fn default_route(purpose: Purpose) -> Route {
    match purpose {
        // Good enough locally; validation and learned success rates catch the rest.
        Purpose::Plan | Purpose::Summarize | Purpose::TestPlan => Route::PreferLocal,
        // Local output was duplicated/mis-scoped (reflect) or miscalibrated (classify),
        // and bad patterns poison the learning loop. Haiku is cheap.
        Purpose::Reflect | Purpose::Classify => Route::PreferClaude,
        Purpose::VisualCheck => Route::ClaudeOnly,
    }
}

/// Recent local calls considered when deciding whether to skip the local model.
const ROUTE_WINDOW: usize = 20;
const ROUTE_MIN_CALLS: i64 = 5;
const ROUTE_MIN_SUCCESS: f64 = 0.6;
/// When the local model is being skipped, still try it first every Nth call.
const ROUTE_PROBE_EVERY: i64 = 10;

#[derive(Debug, Clone)]
pub struct JsonRequest {
    pub purpose: Purpose,
    pub system: String,
    pub user: String,
    pub schema: Value,
    pub max_tokens: u32,
    /// PNG images shown before the text (Claude only).
    pub images: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub value: Value,
    pub model: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Local,
    Claude,
    /// No model: a plan reused from an earlier goal like it (fast-tracking).
    Cache,
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Claude => "claude",
            Self::Cache => "cache",
        }
    }
}

/// Scripted backend for tests.
#[derive(Debug, Default)]
pub struct MockBackend {
    replies: Mutex<VecDeque<Result<Value, String>>>,
}

impl MockBackend {
    pub fn new(replies: impl IntoIterator<Item = Result<Value, String>>) -> Self {
        Self { replies: Mutex::new(replies.into_iter().collect()) }
    }
}

#[derive(Debug)]
pub enum Backend {
    Ollama(OllamaClient),
    Claude(ClaudeClient),
    Mock(MockBackend),
}

impl Backend {
    async fn complete_json(&self, req: &JsonRequest) -> Result<Reply> {
        match self {
            Self::Ollama(c) => c.complete_json(req).await,
            Self::Claude(c) => c.complete_json(req).await,
            Self::Mock(m) => {
                let next = m.replies.lock().unwrap().pop_front().unwrap_or(Err("mock exhausted".into()));
                next.map(|value| Reply { value, model: "mock".into(), input_tokens: None, output_tokens: None })
                    .map_err(|e| anyhow!(e))
            }
        }
    }
}

/// Result of a routed call, with the backend that produced it.
#[derive(Debug)]
pub struct Routed<T> {
    pub value: T,
    pub backend: BackendKind,
    pub model: String,
    /// Earlier backends that failed, with their errors.
    pub escalations: Vec<(BackendKind, String)>,
}

#[derive(Debug)]
pub struct Router {
    mode: LlmMode,
    local: Option<Backend>,
    claude: Option<Backend>,
}

impl Router {
    pub fn from_config(cfg: &LlmConfig) -> Result<Self> {
        let local = Backend::Ollama(OllamaClient::new(&cfg.ollama_host, &cfg.local_model)?);
        let claude = secrets::api_key()
            .map(|(key, _)| ClaudeClient::new(key, &cfg.claude_model, &cfg.claude_fast_model).map(Backend::Claude))
            .transpose()?;
        Ok(Self::new(cfg.mode, Some(local), claude))
    }

    pub fn new(mode: LlmMode, local: Option<Backend>, claude: Option<Backend>) -> Self {
        Self { mode, local, claude }
    }

    pub fn has_claude(&self) -> bool {
        self.claude.is_some()
    }

    /// Backends to try, in order, for this purpose.
    pub fn order(&self, store: &Store, purpose: Purpose) -> Result<Vec<BackendKind>> {
        use BackendKind::*;
        let wanted = match (self.mode, default_route(purpose)) {
            (LlmMode::Local, Route::ClaudeOnly) => {
                bail!("{} needs Claude, but llm.mode is \"local\"", purpose.as_str())
            }
            (LlmMode::Local, _) => vec![Local],
            (LlmMode::Claude, _) | (LlmMode::Hybrid, Route::ClaudeOnly) => vec![Claude],
            (LlmMode::Hybrid, Route::PreferClaude) => vec![Claude, Local],
            (LlmMode::Hybrid, Route::PreferLocal) => {
                let (ok, total) = store.llm_success(purpose.as_str(), Local.as_str(), ROUTE_WINDOW)?;
                let struggling = total >= ROUTE_MIN_CALLS && (ok as f64) < ROUTE_MIN_SUCCESS * total as f64;
                let probe = self.call_count(store, purpose)? % ROUTE_PROBE_EVERY == 0;
                if struggling && !probe { vec![Claude, Local] } else { vec![Local, Claude] }
            }
        };
        let available: Vec<_> = wanted.into_iter().filter(|k| self.backend(*k).is_some()).collect();
        if available.is_empty() {
            bail!(
                "no LLM backend available for {}: set ANTHROPIC_API_KEY or run `pf auth set-key`",
                purpose.as_str()
            );
        }
        Ok(available)
    }

    fn call_count(&self, store: &Store, purpose: Purpose) -> Result<i64> {
        let (_, local) = store.llm_success(purpose.as_str(), "local", usize::MAX >> 1)?;
        let (_, claude) = store.llm_success(purpose.as_str(), "claude", usize::MAX >> 1)?;
        Ok(local + claude)
    }

    fn backend(&self, kind: BackendKind) -> Option<&Backend> {
        match kind {
            BackendKind::Local => self.local.as_ref(),
            BackendKind::Claude => self.claude.as_ref(),
            BackendKind::Cache => None,
        }
    }

    /// Run `req`, parse into `T`, validate with `check`, escalating on any failure.
    pub async fn run<T: DeserializeOwned>(
        &self,
        store: &mut Store,
        req: &JsonRequest,
        check: impl Fn(&T) -> Result<()>,
    ) -> Result<Routed<T>> {
        let mut escalations = Vec::new();
        for kind in self.order(store, req.purpose)? {
            let backend = self.backend(kind).expect("order() only returns available backends");
            let started = Instant::now();
            let outcome = backend.complete_json(req).await.and_then(|reply| {
                let value: T = serde_json::from_value(reply.value.clone())
                    .map_err(|e| anyhow!("output did not match schema: {e}"))?;
                check(&value)?;
                Ok((value, reply))
            });
            let duration_ms = started.elapsed().as_millis() as u64;
            match outcome {
                Ok((value, reply)) => {
                    store.record_llm_call(&LlmCall {
                        purpose: req.purpose.as_str(),
                        backend: kind.as_str(),
                        model: &reply.model,
                        ok: true,
                        error: None,
                        input_tokens: reply.input_tokens,
                        output_tokens: reply.output_tokens,
                        duration_ms,
                    })?;
                    return Ok(Routed { value, backend: kind, model: reply.model, escalations });
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    store.record_llm_call(&LlmCall {
                        purpose: req.purpose.as_str(),
                        backend: kind.as_str(),
                        model: "",
                        ok: false,
                        error: Some(&msg),
                        input_tokens: None,
                        output_tokens: None,
                        duration_ms,
                    })?;
                    escalations.push((kind, msg));
                }
            }
        }
        let detail: Vec<String> = escalations.iter().map(|(k, e)| format!("{}: {e}", k.as_str())).collect();
        bail!("all LLM backends failed for {}:\n  {}", req.purpose.as_str(), detail.join("\n  "))
    }
}

/// Parse model text as JSON, tolerating a surrounding ```json fence.
pub(crate) fn parse_json_text(text: &str) -> Result<Value> {
    // Reasoning models sometimes emit their thinking inline even when asked not to.
    let t = text.rsplit_once("</think>").map_or(text, |(_, after)| after).trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(t);
    serde_json::from_str(t.trim()).map_err(|e| anyhow!("model output is not valid JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    #[derive(Deserialize)]
    struct Out {
        n: i64,
    }

    fn req() -> JsonRequest {
        JsonRequest {
            purpose: Purpose::Summarize,
            system: String::new(),
            user: "x".into(),
            schema: json!({}),
            max_tokens: 10,
            images: vec![],
        }
    }

    fn router(local: Vec<Result<Value, String>>, claude: Vec<Result<Value, String>>) -> Router {
        Router::new(LlmMode::Hybrid, Some(Backend::Mock(MockBackend::new(local))), Some(Backend::Mock(MockBackend::new(claude))))
    }

    #[tokio::test]
    async fn local_success_stays_local() {
        let mut store = Store::open_in_memory().unwrap();
        let r = router(vec![Ok(json!({"n": 1}))], vec![]);
        let out = r.run::<Out>(&mut store, &req(), |_| Ok(())).await.unwrap();
        assert_eq!((out.value.n, out.backend), (1, BackendKind::Local));
    }

    #[tokio::test]
    async fn invalid_local_output_escalates() {
        let mut store = Store::open_in_memory().unwrap();
        let r = router(vec![Ok(json!({"n": -1}))], vec![Ok(json!({"n": 2}))]);
        let out = r
            .run::<Out>(&mut store, &req(), |o| if o.n < 0 { bail!("negative") } else { Ok(()) })
            .await
            .unwrap();
        assert_eq!((out.value.n, out.backend), (2, BackendKind::Claude));
        assert_eq!(out.escalations.len(), 1);
        assert_eq!(store.llm_success("summarize", "local", 10).unwrap(), (0, 1));
    }

    #[tokio::test]
    async fn struggling_local_route_goes_to_claude_first() {
        let store = Store::open_in_memory().unwrap();
        for _ in 0..6 {
            store
                .record_llm_call(&LlmCall {
                    purpose: "summarize",
                    backend: "local",
                    model: "m",
                    ok: false,
                    error: Some("bad"),
                    input_tokens: None,
                    output_tokens: None,
                    duration_ms: 1,
                })
                .unwrap();
        }
        // 6 prior calls: 6 % 10 != 0, so no probe this time.
        let r = router(vec![], vec![]);
        assert_eq!(r.order(&store, Purpose::Summarize).unwrap(), vec![BackendKind::Claude, BackendKind::Local]);
    }

    #[tokio::test]
    async fn local_mode_never_uses_claude() {
        let mut store = Store::open_in_memory().unwrap();
        let r = Router::new(LlmMode::Local, Some(Backend::Mock(MockBackend::new([Err("down".into())]))), Some(Backend::Mock(MockBackend::default())));
        assert!(r.run::<Out>(&mut store, &req(), |_| Ok(())).await.is_err());
        assert!(r.order(&store, Purpose::VisualCheck).is_err());
    }

    #[test]
    fn parses_fenced_json() {
        assert_eq!(parse_json_text("```json\n{\"a\":1}\n```").unwrap(), json!({"a": 1}));
        assert!(parse_json_text("nope").is_err());
        assert_eq!(parse_json_text("<think>hmm {</think>\n{\"a\":2}").unwrap(), json!({"a": 2}));
    }
}
