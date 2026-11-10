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

pub mod config;
pub mod features;
pub mod graphiti;
pub mod hooks;
pub mod ledger;
pub mod llm;
pub mod net;
pub mod recall;
pub mod stack;
pub mod sync;
pub mod writeback;

use std::fmt;
use std::path::Path;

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
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Worked => "worked",
            Kind::Failed => "failed",
            Kind::Decision => "decision",
            Kind::Environment => "environment",
            Kind::Note => "note",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "worked" | "success" => Kind::Worked,
            "failed" | "failure" => Kind::Failed,
            "decision" => Kind::Decision,
            "environment" | "env" => Kind::Environment,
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
        }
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
                self.text
            ),
            None => format!(
                "[{}] {} noted: {}",
                self.kind.as_str(),
                self.author,
                self.text
            ),
        }
    }
}

/// The project a folder belongs to: the name of the enclosing git repository,
/// or of the folder itself.
pub fn project_name(cwd: &Path) -> String {
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        if d.join(".git").exists() {
            return file_name(d);
        }
        dir = d.parent();
    }
    file_name(cwd)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "home".into())
}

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
            "  cargo fmt broke pf-core  ",
        );
        assert_eq!(e.text, "cargo fmt broke pf-core");
        e.validate().unwrap();
        let line = serde_json::to_string(&e).unwrap();
        assert!(line.contains("\"space\":\"team\""));
        let back: Episode = serde_json::from_str(&line).unwrap();
        assert_eq!(back, e);
        assert!(e.graph_name().ends_with(&e.uuid));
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
