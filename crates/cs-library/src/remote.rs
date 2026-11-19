//! Library ↔ bucket: push new collection versions (with the blobs and
//! indexes the bucket lacks), sync manifests and indexes down, and fetch file
//! contents only when they are read.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::Serialize;
use serde_json::json;

use crate::chunk::{self, Chunk, IndexLine};
use crate::{Library, MODEL, Manifest, is_sha256, safe_rel_path, sha256_hex};
use cs_memory::sync::Worker;

#[derive(Debug, Default, Serialize)]
pub struct PushReport {
    pub collections: Vec<String>,
    pub blobs_uploaded: usize,
    pub blobs_already_there: usize,
    pub indexes_uploaded: usize,
    pub bytes_uploaded: u64,
    /// Collections still waiting (offline or failed), with the reason.
    pub queued: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct SyncReport {
    pub versions_seen: usize,
    pub collections_updated: Vec<String>,
    pub collections_removed: Vec<String>,
    pub indexes_downloaded: usize,
    pub errors: Vec<String>,
}

fn blob_key(prefix: &str, sha: &str) -> String {
    format!("{prefix}blobs/{sha}")
}

fn index_name(sha: &str) -> String {
    format!("{sha}.{MODEL}.idx.gz")
}

fn index_key(prefix: &str, sha: &str) -> String {
    format!("{prefix}index/{}", index_name(sha))
}

/// A blob's index as uploaded: gzip'd JSON lines.
pub fn encode_index(chunks: &[(Chunk, Vec<f32>)]) -> Result<Vec<u8>> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    for (c, emb) in chunks {
        let (q, s) = chunk::quantize(emb);
        let line = IndexLine {
            n: c.n,
            start: c.start,
            end: c.end,
            text: c.text.clone(),
            q,
            s,
        };
        serde_json::to_writer(&mut gz, &line)?;
        gz.write_all(b"\n")?;
    }
    Ok(gz.finish()?)
}

pub fn decode_index(gz: &[u8]) -> Result<Vec<(Chunk, Vec<f32>)>> {
    let mut text = String::new();
    // Indexes are small; cap what a hostile one could expand to.
    GzDecoder::new(gz)
        .take(256 * 1024 * 1024)
        .read_to_string(&mut text)?;
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let l: IndexLine = serde_json::from_str(line)?;
        let emb = chunk::dequantize(&l.q, l.s).ok_or_else(|| anyhow!("bad embedding"))?;
        if emb.len() != cs_core::embed::DIM {
            bail!(
                "index has {}-dim embeddings, expected {}",
                emb.len(),
                cs_core::embed::DIM
            );
        }
        out.push((
            Chunk {
                n: l.n,
                start: l.start,
                end: l.end,
                text: l.text,
            },
            emb,
        ));
    }
    Ok(out)
}

/// Upload every collection changed here. Each blob and index is checked
/// against the bucket first (HEAD), so the team stores identical files once.
pub fn push(lib: &mut Library) -> Result<PushReport> {
    let mut report = PushReport::default();
    let pending = lib.store.pending_collections()?;
    if pending.is_empty() {
        return Ok(report);
    }
    let prefix = lib.team_prefix()?;
    let worker = Worker::new(&lib.cfg)?;
    for m in pending {
        match push_one(lib, &worker, &prefix, &m, &mut report) {
            Ok(key) => {
                lib.store.mark_pushed(&m, &key)?;
                report.collections.push(m.collection.clone());
            }
            Err(e) => report.queued.push(format!("{}: {e:#}", m.collection)),
        }
    }
    Ok(report)
}

fn push_one(
    lib: &Library,
    worker: &Worker,
    prefix: &str,
    m: &Manifest,
    report: &mut PushReport,
) -> Result<String> {
    // What this version needs in the bucket.
    let mut wanted: BTreeMap<String, (String, bool)> = BTreeMap::new(); // key -> (sha, is_index)
    for f in &m.files {
        wanted.insert(blob_key(prefix, &f.sha256), (f.sha256.clone(), false));
        if f.indexed {
            wanted.insert(index_key(prefix, &f.sha256), (f.sha256.clone(), true));
        }
    }
    let unknown: Vec<String> = wanted
        .keys()
        .filter(|k| !lib.store.is_uploaded(k).unwrap_or(false))
        .cloned()
        .collect();
    let there = worker.existing(&unknown)?;
    for key in &unknown {
        let (sha, is_index) = &wanted[key];
        if there.contains(key) {
            if !is_index {
                report.blobs_already_there += 1;
            }
            lib.store.mark_uploaded(key)?;
            continue;
        }
        let (params, body) = if *is_index {
            let body = encode_index(&lib.store.chunks_of(sha)?)?;
            (
                json!({"kind": "index", "name": index_name(sha), "size": body.len()}),
                body,
            )
        } else {
            let body = lib
                .cached_blob(sha)
                .with_context(|| format!("file {sha} is no longer cached; add the folder again"))?;
            (
                json!({"kind": "blob", "name": sha, "size": body.len()}),
                body,
            )
        };
        let n = body.len() as u64;
        worker.put_object(params, body)?;
        lib.store.mark_uploaded(key)?;
        report.bytes_uploaded += n;
        if *is_index {
            report.indexes_uploaded += 1;
        } else {
            report.blobs_uploaded += 1;
        }
    }
    let manifest = serde_json::to_vec(m)?;
    let name = format!(
        "{}-{}.json",
        chrono::Utc::now().format("%Y-%m-%d"),
        uuid::Uuid::new_v4()
    );
    worker.put_object(
        json!({"kind": "collection", "collection": m.collection, "name": name, "size": manifest.len()}),
        manifest,
    )
}

/// Bring manifests and indexes up to date. File contents are not downloaded.
pub fn sync(lib: &mut Library) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let prefix = lib.team_prefix()?;
    let worker = Worker::new(&lib.cfg)?;
    let objects = worker.list_library()?;
    report.versions_seen = objects.len();

    // Newest version of each collection (by upload time, then key).
    let mut newest: BTreeMap<String, &cs_memory::sync::RemoteObject> = BTreeMap::new();
    for o in &objects {
        let rest = o
            .key
            .strip_prefix(&format!("{prefix}collections/"))
            .unwrap_or_default();
        let Some(id) = rest.split('/').next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let better = newest
            .get(id)
            .is_none_or(|cur| (&o.last_modified, &o.key) > (&cur.last_modified, &cur.key));
        if better {
            newest.insert(id.to_string(), o);
        }
    }
    let todo: Vec<String> = newest
        .values()
        .map(|o| o.key.clone())
        .filter(|k| !lib.store.is_seen(k).unwrap_or(false))
        .collect();

    for (key, body) in worker.get_bytes(&todo)? {
        let result = body.and_then(|b| {
            let m: Manifest = serde_json::from_slice(&b)?;
            m.validate()?;
            Ok(m)
        });
        let m = match result {
            Ok(m) => m,
            Err(e) => {
                report.errors.push(format!("{key}: {e:#}"));
                continue;
            }
        };
        // A local version not uploaded yet wins over the bucket's.
        if lib
            .store
            .pending_collections()?
            .iter()
            .any(|p| p.collection == m.collection)
        {
            continue;
        }
        let missing: Vec<String> = m
            .files
            .iter()
            .filter(|f| f.indexed && lib.store.index_state(&f.sha256).ok().flatten().is_none())
            .map(|f| index_key(&prefix, &f.sha256))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for (ikey, body) in worker.get_bytes(&missing)? {
            let sha = ikey
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .split('.')
                .next()
                .unwrap_or_default()
                .to_string();
            match body.and_then(|b| decode_index(&b)) {
                Ok(chunks) => {
                    lib.store.put_chunks(&sha, &chunks)?;
                    lib.store.mark_uploaded(&ikey)?;
                    report.indexes_downloaded += 1;
                }
                Err(e) => report.errors.push(format!("{ikey}: {e:#}")),
            }
        }
        lib.store.put_collection(&m, None, false, Some(&key))?;
        lib.store.mark_seen(&key)?;
        if m.deleted {
            report.collections_removed.push(m.collection);
        } else {
            report.collections_updated.push(m.collection);
        }
    }
    Ok(report)
}

/// A file's contents: from the cache, else downloaded, verified and cached.
pub fn blob(lib: &Library, sha: &str) -> Result<Vec<u8>> {
    anyhow::ensure!(is_sha256(sha), "bad hash");
    if let Some(b) = lib.cached_blob(sha) {
        return Ok(b);
    }
    // Teammates first (peer to peer); the Worker only if one is set up.
    if let Some(fetch) = crate::FETCHER.get() {
        match fetch(sha) {
            Ok(body) => {
                if sha256_hex(&body) != sha {
                    bail!("the file a teammate sent does not match its hash; not using it");
                }
                lib.cache_blob(sha, &body)?;
                return Ok(body);
            }
            Err(e) if !lib.cfg.sync_enabled() => return Err(e),
            Err(_) => {}
        }
    }
    let prefix = lib.team_prefix()?;
    let worker = Worker::new(&lib.cfg)?;
    let (_, body) = worker
        .get_bytes(&[blob_key(&prefix, sha)])?
        .pop()
        .context("no response")?;
    let body = body?;
    if sha256_hex(&body) != sha {
        bail!("downloaded file does not match its hash; not using it");
    }
    lib.cache_blob(sha, &body)?;
    Ok(body)
}

#[derive(Debug, Serialize)]
pub struct ReadResult {
    pub collection: String,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
    pub text: String,
}

/// Read a file from a collection (lines `start..=end`, 1-based; at most 2000 lines).
pub fn read(
    lib: &Library,
    collection: &str,
    path: &str,
    start: Option<usize>,
    end: Option<usize>,
) -> Result<ReadResult> {
    let f = lib
        .store
        .file(collection, path)?
        .with_context(|| format!("no file {path} in {collection}"))?;
    let bytes = blob(lib, &f.sha256)?;
    let text = chunk::as_text(&bytes).with_context(|| {
        format!(
            "{path} is binary ({} bytes); use pull to save it",
            bytes.len()
        )
    })?;
    let lines: Vec<&str> = text.lines().collect();
    let start = start.unwrap_or(1).max(1);
    let end = end
        .unwrap_or(start + 1999)
        .min(start + 1999)
        .min(lines.len().max(1));
    let body = if start > lines.len() {
        String::new()
    } else {
        lines[start - 1..end].join("\n")
    };
    Ok(ReadResult {
        collection: collection.into(),
        path: path.into(),
        start_line: start,
        end_line: end,
        total_lines: lines.len(),
        text: body,
    })
}

#[derive(Debug, Default, Serialize)]
pub struct PullReport {
    pub dest: PathBuf,
    pub written: usize,
    pub unchanged: usize,
    pub bytes_downloaded: u64,
}

/// Write a whole collection (or the files under `subdir`) to `dest`.
pub fn pull(
    lib: &Library,
    collection: &str,
    dest: &Path,
    subdir: Option<&str>,
) -> Result<PullReport> {
    let m = lib
        .store
        .manifest(collection)?
        .with_context(|| format!("no collection {collection}"))?;
    let mut report = PullReport {
        dest: dest.to_path_buf(),
        ..Default::default()
    };
    for f in m.files.iter().filter(|f| {
        subdir.is_none_or(|d| {
            f.path == d || f.path.starts_with(&format!("{}/", d.trim_end_matches('/')))
        })
    }) {
        anyhow::ensure!(safe_rel_path(&f.path), "unsafe path {}", f.path);
        let target = dest.join(&f.path);
        if std::fs::read(&target).is_ok_and(|b| sha256_hex(&b) == f.sha256) {
            report.unchanged += 1;
            continue;
        }
        let cached = lib.cached_blob(&f.sha256).is_some();
        let bytes = blob(lib, &f.sha256)?;
        if !cached {
            report.bytes_downloaded += bytes.len() as u64;
        }
        std::fs::create_dir_all(target.parent().context("no parent")?)?;
        std::fs::write(&target, bytes)?;
        report.written += 1;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_round_trip() {
        let v: Vec<f32> = (0..cs_core::embed::DIM)
            .map(|i| if i == 3 { 1.0 } else { 0.0 })
            .collect();
        let c = vec![(
            Chunk {
                n: 0,
                start: 1,
                end: 2,
                text: "fn a()".into(),
            },
            v.clone(),
        )];
        let back = decode_index(&encode_index(&c).unwrap()).unwrap();
        assert_eq!(back[0].0, c[0].0);
        assert!((back[0].1[3] - 1.0).abs() < 1e-3);
        assert!(decode_index(b"not gzip").is_err());
    }
}
