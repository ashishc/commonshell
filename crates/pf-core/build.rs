//! Fetch all-MiniLM-L6-v2 (Apache-2.0) at a pinned revision, verify checksums,
//! convert weights to f16, and leave them in OUT_DIR for `include_bytes!`.
//! Set PF_MODEL_DIR to a directory holding the three files to build offline.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

const REVISION: &str = "1110a243fdf4706b3f48f1d95db1a4f5529b4d41";
const FILES: [(&str, &str); 3] = [
    ("config.json", "953f9c0d463486b10a6871cc2fd59f223b2c70184f49815e7efbcab5d8908b41"),
    ("tokenizer.json", "be50c3628f2bf5bb5e3a7f17b1f74611b2561a3a27eeab05e5aa30f411572037"),
    ("model.safetensors", "53aa51172d142c89d9012cce15ae4d6cc0ca6895895114379cacb4fab128d9db"),
];

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn fetch(name: &str, sha: &str, out: &Path) -> Vec<u8> {
    let dest = out.join(name);
    if let Ok(bytes) = std::fs::read(&dest)
        && sha256_hex(&bytes) == sha
    {
        return bytes;
    }
    if let Some(dir) = std::env::var_os("PF_MODEL_DIR") {
        std::fs::copy(PathBuf::from(dir).join(name), &dest).expect("copying model file from PF_MODEL_DIR");
    } else {
        let url = format!("https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/{REVISION}/{name}");
        let status = Command::new("curl")
            .args(["-sSfL", "--retry", "3", "-o"])
            .arg(&dest)
            .arg(&url)
            .status()
            .expect("running curl (or set PF_MODEL_DIR)");
        assert!(status.success(), "downloading {url} failed; set PF_MODEL_DIR to build offline");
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
    println!("cargo:rerun-if-env-changed=PF_MODEL_DIR");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut model = Vec::new();
    for (name, sha) in FILES {
        let bytes = fetch(name, sha, &out);
        if name == "model.safetensors" {
            model = bytes;
        }
    }
    let f16_path = out.join("minilm.f16.safetensors");
    if !f16_path.exists() {
        std::fs::write(&f16_path, to_f16(&model)).unwrap();
    }
}
