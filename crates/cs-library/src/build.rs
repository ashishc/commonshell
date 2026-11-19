//! Adding a file, folder or codebase to the library: walk it (respecting
//! `.gitignore`), hash and cache every file, index the text ones, and record
//! a new version of the collection, marked for upload.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::chunk::{self, Chunk};
use crate::{
    FileEntry, Library, MAX_FILE_BYTES, MAX_FILES, MAX_INDEX_BYTES, MODEL, Manifest, rel_path,
    sha256_hex,
};

/// Chunks embedded per model call.
const BATCH: usize = 32;

#[derive(Debug, Default, Serialize)]
pub struct AddReport {
    pub collection: String,
    pub files: usize,
    pub bytes: u64,
    /// Files whose text was indexed now (others were already indexed, or are binary).
    pub newly_indexed: usize,
    pub chunks: usize,
    /// Skipped files and why.
    pub skipped: Vec<String>,
}

/// Add (or update) a collection from `path`. `id` defaults to the folder name.
pub fn add(
    lib: &mut Library,
    path: &Path,
    id: Option<&str>,
    title: Option<&str>,
    team: Option<&str>,
) -> Result<AddReport> {
    let path = path
        .canonicalize()
        .with_context(|| format!("{} not found", path.display()))?;
    let default_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "files".into());
    let id = cs_memory::config::sanitize_id(id.unwrap_or(&default_name));
    if id.is_empty() {
        bail!("give the collection an id (letters, digits, - or _)");
    }
    let (root, files) = if path.is_file() {
        (
            path.parent().context("file has no folder")?.to_path_buf(),
            vec![path.clone()],
        )
    } else {
        (path.clone(), walk(&path)?)
    };

    let mut report = AddReport {
        collection: id.clone(),
        ..Default::default()
    };
    let mut entries = Vec::new();
    let mut to_index: Vec<(String, Vec<Chunk>)> = Vec::new();
    for file in files {
        let Some(rel) = rel_path(&root, &file) else {
            continue;
        };
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        if size > MAX_FILE_BYTES {
            report.skipped.push(format!(
                "{rel}: larger than {} MB",
                MAX_FILE_BYTES / 1024 / 1024
            ));
            continue;
        }
        let bytes = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) => {
                report.skipped.push(format!("{rel}: {e}"));
                continue;
            }
        };
        let sha = sha256_hex(&bytes);
        lib.cache_blob(&sha, &bytes)?;
        let indexed = match lib.store.index_state(&sha)? {
            Some(s) => s == crate::store::IndexState::Indexed,
            None => match chunk::as_text(&bytes).filter(|_| size <= MAX_INDEX_BYTES) {
                Some(text) => {
                    let chunks = chunk::chunks(text);
                    if chunks.is_empty() {
                        lib.store.set_not_indexable(&sha)?;
                        false
                    } else {
                        if !to_index.iter().any(|(s, _)| *s == sha) {
                            to_index.push((sha.clone(), chunks));
                        }
                        true
                    }
                }
                None => {
                    lib.store.set_not_indexable(&sha)?;
                    false
                }
            },
        };
        report.bytes += size;
        entries.push(FileEntry {
            path: rel,
            sha256: sha,
            size,
            indexed,
        });
    }
    if entries.is_empty() {
        bail!("nothing to add in {}", path.display());
    }

    report.newly_indexed = to_index.len();
    for (sha, chunks) in to_index {
        let embedded = embed_chunks(&chunks)?;
        report.chunks += embedded.len();
        lib.store.put_chunks(&sha, &embedded)?;
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    report.files = entries.len();
    let title = title
        .map(str::to_string)
        .or_else(|| lib.store.manifest(&id).ok().flatten().map(|m| m.title))
        .unwrap_or(default_name);
    // An update stays in the collection's team unless told otherwise.
    let team = team
        .map(str::to_string)
        .or_else(|| lib.store.manifest(&id).ok().flatten().and_then(|m| m.team));
    let manifest = Manifest {
        version: 1,
        collection: id,
        title,
        author: lib.cfg.user_id.clone(),
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        model: MODEL.into(),
        deleted: false,
        files: entries,
        team,
        by: None,
        sig: None,
    };
    lib.store
        .put_collection(&manifest, Some(&path.display().to_string()), true, None)?;
    Ok(report)
}

/// Mark a collection removed: a tombstone version is uploaded on the next push.
pub fn remove(lib: &mut Library, id: &str) -> Result<()> {
    let mut m = lib
        .store
        .manifest(id)?
        .with_context(|| format!("no collection {id}"))?;
    m.deleted = true;
    m.files.clear();
    m.author = lib.cfg.user_id.clone();
    m.created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    // A new, unsigned version (signed when shared).
    m.by = None;
    m.sig = None;
    // Kept (hidden) as pending until the tombstone is uploaded.
    lib.store.put_collection(&m, None, true, None)
}

fn embed_chunks(chunks: &[Chunk]) -> Result<Vec<(Chunk, Vec<f32>)>> {
    let model = cs_core::embed::embedder()?;
    let mut out = Vec::with_capacity(chunks.len());
    for batch in chunks.chunks(BATCH) {
        let texts: Vec<&str> = batch.iter().map(|c| c.text.as_str()).collect();
        for (c, e) in batch.iter().zip(model.embed(&texts)?) {
            out.push((c.clone(), e));
        }
    }
    Ok(out)
}

/// Files under `root`, honouring `.gitignore`, `.ignore` and git excludes;
/// hidden files are included, `.git` is not.
fn walk(root: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walker {
        let entry = entry?;
        if entry.file_type().is_some_and(|t| t.is_file()) {
            out.push(entry.into_path());
            if out.len() > MAX_FILES {
                bail!(
                    "more than {MAX_FILES} files under {}; add a smaller folder",
                    root.display()
                );
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_respects_gitignore_and_skips_git() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        std::fs::write(r.join(".gitignore"), "target/\n*.log\n").unwrap();
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::create_dir_all(r.join("target")).unwrap();
        std::fs::create_dir_all(r.join(".git")).unwrap();
        std::fs::write(r.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(r.join("target/out.bin"), "x").unwrap();
        std::fs::write(r.join("debug.log"), "x").unwrap();
        std::fs::write(r.join(".git/config"), "x").unwrap();
        std::fs::write(r.join(".env.example"), "A=1").unwrap();
        let names: Vec<String> = walk(r)
            .unwrap()
            .iter()
            .map(|p| rel_path(r, p).unwrap())
            .collect();
        assert_eq!(names, [".env.example", ".gitignore", "src/main.rs"]);
    }
}
