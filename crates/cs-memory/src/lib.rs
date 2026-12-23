//! Learning memory: what worked and what didn't in each Claude session, kept
//! in a local temporal knowledge graph (Graphiti on FalkorDB) and reused in
//! the next session.
//!
//! Every learning is an [`Episode`]. Episodes live in two spaces: `private`
//! (never leaves this machine) and `team` (shared through an append-only log in
//! object storage, see [`sync`]). The [`ledger`] is the local source of truth:
//! it dedupes on episode UUID, so re-running ingestion or sync never adds an
//! episode twice.
//!
//! Every network call has a timeout and one retry ([`net`]); when one fails the
//! work stays queued in the ledger and the session carries on offline.

pub mod antigravity;
pub mod config;
pub mod features;
pub mod forget;
pub mod grading;
pub mod graphiti;
pub mod guidance;
pub mod hints;
pub mod hooks;
pub mod ledger;
pub mod knowledge;
pub mod learnlog;
pub mod llm;
pub mod maintain;
pub mod net;
pub mod procedure;
pub mod projects;
pub mod recall;
pub mod research;
pub mod search;
pub mod secrets;
pub mod share;
pub mod stack;
pub mod sync;
pub mod tokens;
pub mod trim;
pub mod trust;
pub mod writeback;

use std::fmt;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

pub use config::Config;
pub use features::{Feature, Features};
pub use ledger::Ledger;

/// Which memory space an episode belongs to. Doubles as its Graphiti group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Space {
    /// This user's own learnings. Never uploaded.
    Private,
    /// Learnings the whole team should reuse. The only space that syncs.
    Team,
}

impl Space {
    pub fn as_str(self) -> &'static str {
        match self {
            Space::Private => "private",
            Space::Team => "team",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "private" => Ok(Space::Private),
            "team" => Ok(Space::Team),
            other => bail!("unknown memory space `{other}` (use private or team)"),
        }
    }
}

impl fmt::Display for Space {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What kind of learning an episode records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An approach that worked.
    Worked,
    /// An approach that failed, and why.
    Failed,
    /// A decision and its reason.
    Decision,
    /// A fact about the environment (tooling, versions, paths, quirks).
    Environment,
    /// Anything else worth remembering.
    Note,
    /// A way to get something done here: steps that worked where the obvious
    /// command failed, and how to verify (see [`procedure`]).
    Procedure,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Worked => "worked",
            Kind::Failed => "failed",
            Kind::Decision => "decision",
            Kind::Environment => "environment",
            Kind::Note => "note",
            Kind::Procedure => "procedure",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "worked" | "success" => Kind::Worked,
            "failed" | "failure" => Kind::Failed,
            "decision" => Kind::Decision,
            "environment" | "env" => Kind::Environment,
            "procedure" => Kind::Procedure,
            _ => Kind::Note,
        }
    }
}

/// One learning: the unit of storage, ingestion and sync. Serialized as one
/// JSON line in the sync log, so the field names are a wire format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    pub uuid: String,
    /// User ID of whoever recorded it.
    pub author: String,
    /// RFC 3339, UTC.
    pub created_at: String,
    pub space: Space,
    pub text: String,
    #[serde(default = "default_kind")]
    pub kind: Kind,
    /// Project the learning came from (repository or folder name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// For a failed approach: what made it fail. Required when recording one;
    /// episodes from older clients may not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// For a failed approach: what to do instead, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead: Option<String>,
    /// For a team episode: the team it is shared with (see `cs-team`). Unset
    /// until the episode is first shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// For a team episode: the device key of whoever shared it, and their
    /// signature over [`Episode::signed_bytes`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
    /// The coding agent it came from, when not Claude Code (`kiro`, `opencode`, …).
    /// Informational: not signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// For a procedure: the request, the steps that worked, and how to verify.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procedure: Option<procedure::Procedure>,
}

/// Why a failed approach failed, and what to do instead.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reason {
    pub why: Option<String>,
    pub instead: Option<String>,
}

impl Reason {
    pub fn new(why: Option<&str>, instead: Option<&str>) -> Self {
        let clean = |s: Option<&str>| {
            s.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        Self {
            why: clean(why),
            instead: clean(instead),
        }
    }
}

fn default_kind() -> Kind {
    Kind::Note
}

impl Episode {
    pub fn new(
        author: &str,
        space: Space,
        kind: Kind,
        project: Option<String>,
        text: &str,
    ) -> Self {
        Self {
            uuid: uuid::Uuid::new_v4().to_string(),
            author: author.to_string(),
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            space,
            text: text.trim().to_string(),
            kind,
            project,
            why: None,
            instead: None,
            team: None,
            by: None,
            sig: None,
            agent: None,
            procedure: None,
        }
    }

    /// What a team member signs when sharing the episode: every field a
    /// reader relies on, one per line, so the bytes don't depend on JSON
    /// formatting. The author's name is not included: readers take it from
    /// the team's member list.
    ///
    /// Signed under the name from before the rename, which teammates on older
    /// versions check; see [`Episode::accepted_bytes`].
    pub fn signed_bytes(&self) -> Vec<u8> {
        self.signed_bytes_in(cs_core::legacy::EPISODE_CONTEXT)
    }

    /// What a valid signature may be over: [`Episode::signed_bytes`], or the
    /// same under the new name, which a later version will sign.
    pub fn accepted_bytes(&self) -> [Vec<u8>; 2] {
        [self.signed_bytes(), self.signed_bytes_in("commonshell-episode-v1")]
    }

    fn signed_bytes_in(&self, context: &str) -> Vec<u8> {
        let opt = |o: &Option<String>| o.clone().unwrap_or_default();
        [
            context.to_string(),
            self.uuid.clone(),
            opt(&self.team),
            opt(&self.by),
            self.created_at.clone(),
            self.kind.as_str().to_string(),
            opt(&self.project),
            self.text.clone(),
            opt(&self.why),
            opt(&self.instead),
        ]
        .map(|f| f.replace('\\', "\\\\").replace('\n', "\\n"))
        .join("\n")
        .into_bytes()
    }

    pub fn with_reason(mut self, reason: Reason) -> Self {
        self.why = reason.why;
        self.instead = reason.instead;
        self
    }

    /// Checks for a learning being recorded here (not for pulled ones, which
    /// may predate a rule): a failed approach must say why it failed.
    pub fn check_new(&self) -> Result<()> {
        self.validate()?;
        if self.kind == Kind::Failed && self.why.is_none() {
            bail!("a failed learning needs `why`: what made the approach fail");
        }
        Ok(())
    }

    /// The learning with its reason, as shown in recall and listings.
    pub fn full_text(&self) -> String {
        let mut out = self.text.clone();
        for (label, part) in [("Why it failed", &self.why), ("Instead", &self.instead)] {
            if let Some(p) = part {
                let sep = if out.ends_with(['.', '!', '?']) {
                    " "
                } else {
                    ". "
                };
                out = format!("{out}{sep}{label}: {p}");
            }
        }
        out
    }

    /// Reject records that could not have come from a well-behaved client.
    pub fn validate(&self) -> Result<()> {
        if uuid::Uuid::parse_str(&self.uuid).is_err() {
            bail!("episode uuid is not a UUID: {}", self.uuid);
        }
        if self.author.trim().is_empty() {
            bail!("episode {} has no author", self.uuid);
        }
        if chrono::DateTime::parse_from_rfc3339(&self.created_at).is_err() {
            bail!("episode {} has a bad timestamp", self.uuid);
        }
        if self.text.trim().is_empty() {
            bail!("episode {} is empty", self.uuid);
        }
        Ok(())
    }

    /// Name of the episode in Graphiti. Carries the UUID so the graph can be
    /// checked for duplicates.
    pub fn graph_name(&self) -> String {
        format!("{} ep-{}", self.kind.as_str(), self.uuid)
    }

    /// Body handed to Graphiti for extraction.
    pub fn graph_body(&self) -> String {
        match &self.project {
            Some(p) => format!(
                "[{}] In project {p}, {} noted: {}",
                self.kind.as_str(),
                self.author,
                self.full_text()
            ),
            None => format!(
                "[{}] {} noted: {}",
                self.kind.as_str(),
                self.author,
                self.full_text()
            ),
        }
    }
}

/// The project a folder belongs to: the name of the enclosing git repository
/// (resolving linked git worktrees to their main repository), or of the folder
/// itself.
pub fn project_name(cwd: &Path) -> String {
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        let git = d.join(".git");
        if git.exists() {
            if let Some(name) = worktree_project_name(d, &git) {
                return name;
            }
            return file_name(d);
        }
        dir = d.parent();
    }
    file_name(cwd)
}

/// For a linked git worktree (where `.git` is a file naming a `gitdir` that
/// contains a `commondir` file), resolve the common git directory and return
/// the main repository's project name. Returns `None` for normal checkouts
/// (`.git` directory), submodules, and `--separate-git-dir` checkouts so their
/// existing project tags stay unchanged.
fn worktree_project_name(root: &Path, git: &Path) -> Option<String> {
    if !git.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(git).ok()?;
    let gitdir_raw = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    if gitdir_raw.is_empty() {
        return None;
    }
    let gitdir = root.join(gitdir_raw);
    let commondir_raw = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let commondir_raw = commondir_raw.trim();
    if commondir_raw.is_empty() {
        return None;
    }
    let common = gitdir.join(commondir_raw);
    let normalized = normalize_path(&common);
    let resolved = if normalized.is_dir() {
        normalized
    } else {
        std::fs::canonicalize(&common).unwrap_or(normalized)
    };
    project_name_from_common_dir(&resolved).or_else(|| {
        std::fs::canonicalize(&common)
            .ok()
            .and_then(|c| project_name_from_common_dir(&c))
    })
}

fn project_name_from_common_dir(common: &Path) -> Option<String> {
    let name = common.file_name()?.to_string_lossy();
    if name == ".git" || name == ".bare" {
        return common
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
    }
    let trimmed = name
        .strip_suffix(".git")
        .filter(|s| !s.is_empty())
        .unwrap_or(&name);
    Some(trimmed.to_string())
}

/// Resolve `.` and `..` path components lexically so a symlinked main checkout
/// keeps its link name when `gitdir:` points through it.
fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "home".into())
}

#[cfg(test)]
#[path = "lib.test.rs"]
mod project_name_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episodes_round_trip_and_validate() {
        let e = Episode::new(
            "alice",
            Space::Team,
            Kind::Failed,
            Some("app".into()),
            "  cargo fmt broke cs-core  ",
        );
        assert_eq!(e.text, "cargo fmt broke cs-core");
        e.validate().unwrap();
        let line = serde_json::to_string(&e).unwrap();
        assert!(line.contains("\"space\":\"team\""));
        let back: Episode = serde_json::from_str(&line).unwrap();
        assert_eq!(back, e);
        assert!(e.graph_name().ends_with(&e.uuid));
    }

    #[test]
    fn failed_learnings_keep_why() {
        let e = Episode::new(
            "alice",
            Space::Team,
            Kind::Failed,
            None,
            "cargo fmt on cs-core",
        );
        assert!(
            e.check_new().is_err(),
            "a failure without a reason is refused"
        );
        e.validate().unwrap(); // but one pulled from an older client is still accepted

        let e = e.with_reason(Reason::new(
            Some(" it reformats 40 files "),
            Some("rustfmt the touched files"),
        ));
        e.check_new().unwrap();
        assert_eq!(
            e.full_text(),
            "cargo fmt on cs-core. Why it failed: it reformats 40 files. Instead: rustfmt the touched files"
        );
        let back: Episode = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(back, e);

        // Older episodes have neither field and still parse.
        let old = r#"{"uuid":"6f1c1b8e-2b7a-4f7e-9d44-0c3f5d8e9a10","author":"bob","created_at":"2026-11-01T00:00:00Z","space":"team","text":"x","kind":"failed"}"#;
        let old: Episode = serde_json::from_str(old).unwrap();
        assert_eq!((old.why, old.instead), (None, None));
        assert!(
            !serde_json::to_string(&Episode::new("a", Space::Team, Kind::Note, None, "x"))
                .unwrap()
                .contains("why")
        );
    }

    #[test]
    fn bad_episodes_are_rejected() {
        let mut e = Episode::new("alice", Space::Team, Kind::Note, None, "x");
        e.uuid = "nope".into();
        assert!(e.validate().is_err());
        let mut e = Episode::new("", Space::Team, Kind::Note, None, "x");
        assert!(e.validate().is_err());
        e.author = "a".into();
        e.created_at = "yesterday".into();
        assert!(e.validate().is_err());
    }

    #[test]
    fn project_is_the_repository_name() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("myrepo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        assert_eq!(project_name(&repo.join("src/deep")), "myrepo");
        assert_eq!(project_name(&repo), "myrepo");
    }
}
