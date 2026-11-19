//! Local sentence embeddings: all-MiniLM-L6-v2 compiled into the binary.
//! Nothing is sent over the network.

use std::sync::OnceLock;

use anyhow::{Result, anyhow};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

pub const DIM: usize = 384;
const MAX_TOKENS: usize = 256;

static WEIGHTS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/minilm.f16.safetensors"));
static TOKENIZER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tokenizer.json"));
static CONFIG: &str = include_str!(concat!(env!("OUT_DIR"), "/config.json"));

pub struct Embedder {
    model: BertModel,
    tokenizer: Tokenizer,
}

/// Shared embedder, loaded on first use (~100 ms).
pub fn embedder() -> Result<&'static Embedder> {
    static CELL: OnceLock<Result<Embedder, String>> = OnceLock::new();
    CELL.get_or_init(|| Embedder::load().map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow!("loading embedding model: {e}"))
}

/// Embed one text.
pub fn embed(text: &str) -> Result<Vec<f32>> {
    Ok(embedder()?.embed(&[text])?.remove(0))
}

/// Cosine similarity of two unit vectors.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Little-endian f32 bytes, the format sqlite-vec expects.
pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

impl Embedder {
    fn load() -> Result<Self> {
        let config: Config = serde_json::from_str(CONFIG)?;
        let vb = VarBuilder::from_slice_safetensors(WEIGHTS, DType::F32, &Device::Cpu)?;
        let model = BertModel::load(vb, &config)?;
        let mut tokenizer = Tokenizer::from_bytes(TOKENIZER).map_err(|e| anyhow!("{e}"))?;
        tokenizer.with_padding(Some(PaddingParams::default()));
        tokenizer
            .with_truncation(Some(TruncationParams { max_length: MAX_TOKENS, ..Default::default() }))
            .map_err(|e| anyhow!("{e}"))?;
        Ok(Self { model, tokenizer })
    }

    /// Mean-pooled, L2-normalised embeddings (as sentence-transformers does).
    pub fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let enc = self.tokenizer.encode_batch(texts.to_vec(), true).map_err(|e| anyhow!("{e}"))?;
        let rows = |f: &dyn Fn(&tokenizers::Encoding) -> &[u32]| -> Result<Tensor> {
            let ids: Vec<Tensor> = enc.iter().map(|e| Tensor::new(f(e), &Device::Cpu)).collect::<Result<_, _>>()?;
            Ok(Tensor::stack(&ids, 0)?)
        };
        let ids = rows(&|e| e.get_ids())?;
        let types = rows(&|e| e.get_type_ids())?;
        let mask = rows(&|e| e.get_attention_mask())?;

        let hidden = self.model.forward(&ids, &types, Some(&mask))?; // [batch, seq, dim]
        let mask = mask.to_dtype(DType::F32)?.unsqueeze(2)?; // [batch, seq, 1]
        let summed = hidden.broadcast_mul(&mask)?.sum(1)?;
        let counts = mask.sum(1)?;
        let mean = summed.broadcast_div(&counts)?;
        let norm = mean.sqr()?.sum_keepdim(1)?.sqrt()?;
        Ok(mean.broadcast_div(&norm)?.to_vec2()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_texts_score_higher() {
        let e = embedder().unwrap();
        let v = e
            .embed(&[
                "wait for the page to finish loading before asserting",
                "make sure the app is ready before checking element text",
                "use a monospace font in the terminal",
            ])
            .unwrap();
        assert_eq!(v[0].len(), DIM);
        assert!((cosine(&v[0], &v[0]) - 1.0).abs() < 1e-4);
        let related = cosine(&v[0], &v[1]);
        let unrelated = cosine(&v[0], &v[2]);
        assert!(related > unrelated + 0.2, "related {related}, unrelated {unrelated}");
    }

    #[test]
    fn batch_matches_single() {
        let a = embed("hello world").unwrap();
        let b = embedder().unwrap().embed(&["hello world", "a much longer sentence that forces padding"]).unwrap();
        assert!(cosine(&a, &b[0]) > 0.999);
    }
}

