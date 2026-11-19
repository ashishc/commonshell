//! Team library: files, folders and whole codebases shared with the team
//! through object storage, indexed so they can be searched without
//! downloading them and pulled one file at a time when needed.
//!
//! ```text
//! team/{team}/library/blobs/{sha256}                      file contents, content-addressed
//! team/{team}/library/index/{sha256}.minilm-l6.idx.gz     that file's chunks + embeddings
//! team/{team}/library/collections/{id}/{user}/{date}-{uuid}.json   a collection version
//! ```
//!
//! - **Add** walks a path (respecting `.gitignore`), hashes every file, splits
//!   text into chunks and embeds them locally, and records a collection.
//! - **Push** uploads the blobs and indexes the bucket does not have yet (so
//!   identical files are stored once for the whole team), then a new version
//!   of the collection's manifest. Nothing is ever overwritten.
//! - **Sync** lists collection versions, takes the newest of each, and pulls
//!   only manifests and indexes: search works at once, file contents stay in
//!   the bucket until something reads them.
//! - **Read / pull** fetch blobs on demand, verify their sha256, and cache them.
//!
//! All storage access goes through the Worker's presigned URLs, with the same
//! timeout-and-one-retry policy as learning memory; failures leave work queued.

pub mod api;
pub mod build;
pub mod chunk;
pub mod remote;
pub mod search;
pub mod store;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use store::Store;

/// Embedding model of every index (names the remote index objects).
pub const MODEL: &str = "minilm-l6";
/// Larger files are not added.
pub const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// Larger text files are stored but not indexed.
pub const MAX_INDEX_BYTES: u64 = 1024 * 1024;
/// Safety limit on files per collection.
pub const MAX_FILES: usize = 50_000;

type Fetcher = Box<dyn Fn(&str) -> Result<Vec<u8>> + Send + Sync>;
pub(crate) static FETCHER: std::sync::OnceLock<Fetcher> = std::sync::OnceLock::new();

/// One version of a collection: what the team sees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub collection: String,
    pub title: String,
    pub author: String,
    pub created_at: String,
    pub model: String,
    /// A tombstone: the collection was removed from the library.
    #[serde(default)]
    pub deleted: bool,
    pub files: Vec<FileEntry>,
    /// The team it is shared with (see `cs-team`). Unset until first shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// Device key of whoever shared this version, and their signature over
    /// [`Manifest::signed_bytes`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative, with `/` separators.
    pub path: String,
    pub sha256: String,
    pub size: u64,
    /// An index object exists for this file.
    pub indexed: bool,
}

impl Manifest {
    /// What a team member signs when sharing this version. The author's name
    /// is left out: readers take it from the team's member list.
    ///
    /// Signed under the name from before the rename, which teammates on older
    /// versions check; see [`Manifest::accepted_bytes`].
    pub fn signed_bytes(&self) -> Vec<u8> {
        self.signed_bytes_in(cs_core::legacy::COLLECTION_CONTEXT)
    }

    /// What a valid signature may be over: [`Manifest::signed_bytes`], or the
    /// same under the new name, which a later version will sign.
    pub fn accepted_bytes(&self) -> [Vec<u8>; 2] {
        [self.signed_bytes(), self.signed_bytes_in("commonshell-collection-v1")]
    }

    fn signed_bytes_in(&self, context: &str) -> Vec<u8> {
        serde_json::to_vec(&(
            context,
            &self.collection,
            &self.title,
            &self.created_at,
            &self.model,
            self.deleted,
            &self.files,
            &self.team,
            &self.by,
        ))
        .expect("manifest serializes")
    }

    /// Which of two versions of a collection wins: the later, then by signer.
    pub fn newer_than(&self, other: &Manifest) -> bool {
        (&self.created_at, &self.by) > (&other.created_at, &other.by)
    }

    /// Checks a manifest from the bucket before trusting it.
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            cs_memory::config::sanitize_id(&self.collection) == self.collection
                && !self.collection.is_empty(),
            "bad collection id"
        );
        for f in &self.files {
            anyhow::ensure!(is_sha256(&f.sha256), "bad file hash for {}", f.path);
            anyhow::ensure!(safe_rel_path(&f.path), "unsafe path {}", f.path);
        }
        Ok(())
    }
}

/// The library on this machine plus the team settings it syncs with.
pub struct Library {
    pub home: PathBuf,
    pub cfg: cs_memory::Config,
    pub store: Store,
}

impl Library {
    pub fn open() -> Result<Self> {
        Self::open_at(library_home()?, cs_memory::Config::load()?)
    }

    pub fn open_at(home: PathBuf, cfg: cs_memory::Config) -> Result<Self> {
        std::fs::create_dir_all(home.join("blobs"))?;
        let store = Store::open(&home.join("library.db"))?;
        Ok(Self { home, cfg, store })
    }

    /// Where a blob is cached.
    pub fn blob_path(&self, sha: &str) -> PathBuf {
        self.home.join("blobs").join(&sha[..2]).join(sha)
    }

    /// The cached blob, if present and intact.
    pub fn cached_blob(&self, sha: &str) -> Option<Vec<u8>> {
        let bytes = std::fs::read(self.blob_path(sha)).ok()?;
        (sha256_hex(&bytes) == sha).then_some(bytes)
    }

    /// Fetches a file nobody here has cached, from teammates (set by the app
    /// or CLI that runs the team's endpoint; see `cs-team`).
    pub fn set_fetcher(f: impl Fn(&str) -> Result<Vec<u8>> + Send + Sync + 'static) {
        let _ = FETCHER.set(Box::new(f));
    }

    pub fn cache_blob(&self, sha: &str, bytes: &[u8]) -> Result<()> {
        anyhow::ensure!(sha256_hex(bytes) == sha, "content does not match its hash");
        let p = self.blob_path(sha);
        if p.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(p.parent().context("blob dir")?)?;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }

    pub fn team_prefix(&self) -> Result<String> {
        Ok(format!(
            "team/{}/library/",
            self.cfg
                .team_id
                .as_deref()
                .context("CS_TEAM_ID is not set")?
        ))
    }
}

/// `$CS_LIBRARY_HOME`, else `library` in the data folder
/// ([`cs_core::config::data_dir`]: `~/.commonshell/library`).
pub fn library_home() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("CS_LIBRARY_HOME").or_else(|| std::env::var_os(OLD_LIBRARY_HOME)) {
        return Ok(PathBuf::from(d));
    }
    Ok(cs_core::config::data_dir()?.join("library"))
}

/// `CS_LIBRARY_HOME` before the rename.
const OLD_LIBRARY_HOME: &str = "PF_LIBRARY_HOME"; // rename:keep

pub fn sha256_hex(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A relative path that stays inside the folder it is written to.
pub fn safe_rel_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains('\0')
        && p.split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// The path of `file` under `root`, with `/` separators.
pub fn rel_path(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let s = parts.join("/");
    safe_rel_path(&s).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_paths() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(is_sha256(&sha256_hex(b"x")));
        assert!(!is_sha256("ABC"));
        assert!(safe_rel_path("src/main.rs"));
        for bad in ["", "/etc/passwd", "../x", "a/../b", "a//b", "a\\b", "./a"] {
            assert!(!safe_rel_path(bad), "{bad}");
        }
        assert_eq!(
            rel_path(Path::new("/r"), Path::new("/r/a/b.rs")).as_deref(),
            Some("a/b.rs")
        );
    }

    #[test]
    fn manifests_are_validated() {
        let mut m = Manifest {
            version: 1,
            collection: "webapp".into(),
            title: "Web app".into(),
            author: "alice".into(),
            created_at: "2026-11-09T00:00:00Z".into(),
            model: MODEL.into(),
            deleted: false,
            files: vec![FileEntry {
                path: "a.rs".into(),
                sha256: sha256_hex(b"a"),
                size: 1,
                indexed: true,
            }],
            team: None,
            by: None,
            sig: None,
        };
        m.validate().unwrap();
        m.files[0].path = "../../.ssh/id_rsa".into();
        assert!(m.validate().is_err());
        m.files[0].path = "a.rs".into();
        m.collection = "Web App".into();
        assert!(m.validate().is_err());
    }
}
