//! Where the embedding and reranking models' files come from.
//!
//! By default they are compiled into the binary. With the `external-models`
//! feature (the Mac release) they are read from a `models` folder shipped
//! beside the binary instead (`Contents/Resources/models` in the app), so a
//! universal app carries them once rather than once per architecture.

use std::path::PathBuf;

use anyhow::{Result, bail};

/// One of the models' files (`rel` as under the build's `OUT_DIR`, such as
/// `"rerank/tokenizer.json"`).
macro_rules! model_file {
    ($rel:literal) => {{
        #[cfg(not(feature = "external-models"))]
        let bytes: anyhow::Result<std::borrow::Cow<'static, [u8]>> =
            Ok(std::borrow::Cow::Borrowed(&include_bytes!(concat!(env!("OUT_DIR"), "/", $rel))[..]));
        #[cfg(feature = "external-models")]
        let bytes: anyhow::Result<std::borrow::Cow<'static, [u8]>> =
            $crate::models::read($rel).map(std::borrow::Cow::Owned);
        bytes
    }};
}
pub(crate) use model_file;

/// Folders that may hold the models, in the order they are tried.
fn candidates() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("CS_MODELS_DIR").filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(bin) = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok())
        && let Some(dir) = bin.parent()
    {
        dirs.push(dir.join("../Resources/models")); // Contents/MacOS → Contents/Resources
        dirs.push(dir.join("models"));
    }
    // Where this build left them (a development build run in place).
    dirs.push(PathBuf::from(env!("OUT_DIR")));
    dirs
}

#[cfg_attr(not(feature = "external-models"), allow(dead_code))]
pub(crate) fn read(rel: &str) -> Result<Vec<u8>> {
    let dirs = candidates();
    for dir in &dirs {
        if let Ok(bytes) = std::fs::read(dir.join(rel)) {
            return Ok(bytes);
        }
    }
    let looked: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    bail!("model file {rel} not found (looked in {})", looked.join(", "))
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_from_the_folder_named_by_cs_models_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("rerank")).unwrap();
        std::fs::write(dir.path().join("rerank/config.json"), "{}").unwrap();
        // SAFETY: only this test reads or sets CS_MODELS_DIR.
        unsafe { std::env::set_var("CS_MODELS_DIR", dir.path()) };
        assert_eq!(super::read("rerank/config.json").unwrap(), b"{}");
        unsafe { std::env::remove_var("CS_MODELS_DIR") };
        let err = super::read("no-such-model.bin").unwrap_err().to_string();
        assert!(err.contains("no-such-model.bin not found"), "{err}");
    }
}
