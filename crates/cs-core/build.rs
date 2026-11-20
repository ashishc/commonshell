//! Fetch all-MiniLM-L6-v2 (embeddings) and ms-marco-MiniLM-L6-v2 (reranking),
//! both Apache-2.0, at pinned revisions, verify checksums, convert weights to
//! f16, and leave them in OUT_DIR for `include_bytes!`.
//! To build offline, set CS_MODEL_DIR to a directory holding the embedder's
//! three files and CS_RERANK_MODEL_DIR to one holding the reranker's.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

const REPO: &str = "sentence-transformers/all-MiniLM-L6-v2";
const REVISION: &str = "1110a243fdf4706b3f48f1d95db1a4f5529b4d41";
const FILES: [(&str, &str); 3] = [
    ("config.json", "953f9c0d463486b10a6871cc2fd59f223b2c70184f49815e7efbcab5d8908b41"),
    ("tokenizer.json", "be50c3628f2bf5bb5e3a7f17b1f74611b2561a3a27eeab05e5aa30f411572037"),
    ("model.safetensors", "53aa51172d142c89d9012cce15ae4d6cc0ca6895895114379cacb4fab128d9db"),
];

const RERANK_REPO: &str = "cross-encoder/ms-marco-MiniLM-L6-v2";
const RERANK_REVISION: &str = "233902d25c440f23af6f7d6e94d2946bac0bee0a";
const RERANK_FILES: [(&str, &str); 3] = [
    ("config.json", "380e02c93f431831be65d99a4e7e5f67c133985bf2e77d9d4eba46847190bacc"),
    ("tokenizer.json", "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66"),
    ("model.safetensors", "821d1aa69520101d6e0737f78a042ae25b19e5cb9160701909d10434f4aeb0ae"),
];

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn fetch(repo: &str, revision: &str, dir_var: &str, name: &str, sha: &str, out: &Path) -> Vec<u8> {
    let dest = out.join(name);
    if let Ok(bytes) = std::fs::read(&dest)
        && sha256_hex(&bytes) == sha
    {
        return bytes;
    }
    if let Some(dir) = std::env::var_os(dir_var) {
        std::fs::copy(PathBuf::from(dir).join(name), &dest).unwrap_or_else(|e| panic!("copying {name} from {dir_var}: {e}"));
    } else {
        let url = format!("https://huggingface.co/{repo}/resolve/{revision}/{name}");
        let status = Command::new("curl")
            .args(["-sSfL", "--retry", "3", "-o"])
            .arg(&dest)
            .arg(&url)
            .status()
            .unwrap_or_else(|e| panic!("running curl (or set {dir_var}): {e}"));
        assert!(status.success(), "downloading {url} failed; set {dir_var} to build offline");
    }
    let bytes = std::fs::read(&dest).unwrap();
    assert_eq!(sha256_hex(&bytes), sha, "checksum mismatch for {name}");
    bytes
}

fn to_f16(model: &[u8]) -> Vec<u8> {
    use safetensors::{Dtype, SafeTensors, tensor::TensorView};
    let st = SafeTensors::deserialize(model).expect("parsing model.safetensors");
    // Float weights become f16; integer buffers (e.g. position_ids) are kept as-is.
    let converted: Vec<(String, Dtype, Vec<usize>, Vec<u8>)> = st
        .tensors()
        .into_iter()
        .map(|(name, view)| {
            if view.dtype() != Dtype::F32 {
                return (name, view.dtype(), view.shape().to_vec(), view.data().to_vec());
            }
            let data = view
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| half::f16::from_f32(f32::from_le_bytes(*c)).to_le_bytes())
                .collect();
            (name, Dtype::F16, view.shape().to_vec(), data)
        })
        .collect();
    let views: Vec<(&str, TensorView)> = converted
        .iter()
        .map(|(name, dtype, shape, data)| (name.as_str(), TensorView::new(*dtype, shape.clone(), data).unwrap()))
        .collect();
    safetensors::serialize(views, None).expect("writing f16 safetensors")
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CS_MODEL_DIR");
    println!("cargo:rerun-if-env-changed=CS_RERANK_MODEL_DIR");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    model(&out, REPO, REVISION, "CS_MODEL_DIR", &FILES, "minilm.f16.safetensors");
    let rerank = out.join("rerank");
    std::fs::create_dir_all(&rerank).unwrap();
    model(&rerank, RERANK_REPO, RERANK_REVISION, "CS_RERANK_MODEL_DIR", &RERANK_FILES, "model.f16.safetensors");
}

fn model(out: &Path, repo: &str, revision: &str, dir_var: &str, files: &[(&str, &str)], f16_name: &str) {
    let mut weights = Vec::new();
    for (name, sha) in files {
        let bytes = fetch(repo, revision, dir_var, name, sha, out);
        if *name == "model.safetensors" {
            weights = bytes;
        }
    }
    let f16_path = out.join(f16_name);
    if !f16_path.exists() {
        std::fs::write(&f16_path, to_f16(&weights)).unwrap();
    }
}
