//! Local reranking: ms-marco-MiniLM-L6-v2, a cross-encoder compiled into the
//! binary. It reads a query and a text together and scores how well the text
//! answers it, which ranks far better than comparing two embeddings and, unlike
//! cosine, has a cutoff that means something: above [`RELEVANT`] the text is
//! about the query. Nothing is sent over the network.

use std::sync::OnceLock;

use anyhow::{Result, anyhow};
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::{Linear, Module, VarBuilder, linear};
use candle_transformers::models::bert::{BertModel, Config};
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

/// Scores (logits) at or above this mean the text is about the query. Measured
/// on 123 real learnings: right answers to typed questions scored 0.7 and up,
/// unrelated questions' best texts −5.4 and below; error messages matched to
/// the failure they describe scored above 0, with no other error above it.
pub const RELEVANT: f32 = 0.0;
const MAX_TOKENS: usize = 320;

static WEIGHTS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rerank/model.f16.safetensors"));
static TOKENIZER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rerank/tokenizer.json"));
static CONFIG: &str = include_str!(concat!(env!("OUT_DIR"), "/rerank/config.json"));

pub struct Reranker {
    model: BertModel,
    pooler: Linear,
    classifier: Linear,
    tokenizer: Tokenizer,
}

/// Shared reranker, loaded on first use.
pub fn reranker() -> Result<&'static Reranker> {
    static CELL: OnceLock<Result<Reranker, String>> = OnceLock::new();
    CELL.get_or_init(|| Reranker::load().map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow!("loading reranking model: {e}"))
}

/// How well each text answers `query` (higher is better; see [`RELEVANT`]).
pub fn score(query: &str, texts: &[&str]) -> Result<Vec<f32>> {
    reranker()?.score(query, texts)
}

impl Reranker {
    fn load() -> Result<Self> {
        let config: Config = serde_json::from_str(CONFIG)?;
        let vb = VarBuilder::from_slice_safetensors(WEIGHTS, DType::F32, &Device::Cpu)?;
        let model = BertModel::load(vb.clone(), &config)?;
        let pooler = linear(config.hidden_size, config.hidden_size, vb.pp("bert.pooler.dense"))?;
        let classifier = linear(config.hidden_size, 1, vb.pp("classifier"))?;
        let mut tokenizer = Tokenizer::from_bytes(TOKENIZER).map_err(|e| anyhow!("{e}"))?;
        tokenizer.with_padding(Some(PaddingParams::default()));
        tokenizer
            .with_truncation(Some(TruncationParams { max_length: MAX_TOKENS, ..Default::default() }))
            .map_err(|e| anyhow!("{e}"))?;
        Ok(Self { model, pooler, classifier, tokenizer })
    }

    pub fn score(&self, query: &str, texts: &[&str]) -> Result<Vec<f32>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let pairs: Vec<(&str, &str)> = texts.iter().map(|t| (query, *t)).collect();
        let enc = self.tokenizer.encode_batch(pairs, true).map_err(|e| anyhow!("{e}"))?;
        let rows = |f: &dyn Fn(&tokenizers::Encoding) -> &[u32]| -> Result<Tensor> {
            let ids: Vec<Tensor> = enc.iter().map(|e| Tensor::new(f(e), &Device::Cpu)).collect::<Result<_, _>>()?;
            Ok(Tensor::stack(&ids, 0)?)
        };
        let ids = rows(&|e| e.get_ids())?;
        let types = rows(&|e| e.get_type_ids())?;
        let mask = rows(&|e| e.get_attention_mask())?;
        let hidden = self.model.forward(&ids, &types, Some(&mask))?; // [batch, seq, dim]
        let cls = hidden.i((.., 0))?; // [batch, dim]
        let pooled = self.pooler.forward(&cls)?.tanh()?;
        let logits = self.classifier.forward(&pooled)?; // [batch, 1]
        Ok(logits.squeeze(1)?.to_vec1()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_scores_above_the_cutoff_and_unrelated_text_below() {
        let s = score(
            "gh pr view fails with not a git repository",
            &[
                "`gh pr view` run from /Users/me (outside any git repo) fails with \"failed to run git: fatal: not a git repository\". Instead: cd into the repo first, or pass -R owner/repo.",
                "The phone app's header text was invisible in dark mode because of a fixed text colour.",
            ],
        )
        .unwrap();
        assert!(s[0] > RELEVANT && s[1] < RELEVANT, "{s:?}");
    }

    #[test]
    #[ignore]
    fn twenty_learnings_take() {
        let doc = "Commonshell phone pairing \"code was already used\" (2026-11-19): on iPhone, opening the camera link in Safari \
fetched the pairing URL twice, so the second request found the token taken. Fix: accept_pair keeps the token for 60 s.";
        let docs = vec![doc; 20];
        score("warm up", &docs[..1]).unwrap();
        let t = std::time::Instant::now();
        score("phone pairing says the code was already used", &docs).unwrap();
        eprintln!("20 learnings: {:?}", t.elapsed());
    }
}
