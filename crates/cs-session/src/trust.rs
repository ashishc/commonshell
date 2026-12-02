//! Trusting a folder before a chat-mode agent starts in it. A terminal tab
//! gets Claude Code's own "trust this folder?" menu; chat mode (`claude -p`,
//! ACP agents) never asks, so Commonshell asks instead, with the same menu
//! card, and remembers the answer in `trusted-folders.json`.
//!
//! A folder is trusted when it or a folder above it was trusted here, or
//! when Claude Code already trusts it (`hasTrustDialogAccepted`).

use std::path::{Path, PathBuf};

use crate::terminal::{PromptOption, TerminalPrompt};

pub const QUESTION: &str = "Do you trust the files in this folder?";
/// The menu keys, as [`crate::Manager::answer`] gets them.
pub const YES: &str = "1";
pub const NO: &str = "2";

pub struct Folders {
    path: PathBuf,
    list: Vec<String>,
}

impl Folders {
    pub fn open(state_dir: &Path) -> Self {
        let path = state_dir.join("trusted-folders.json");
        let list = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { path, list }
    }

    pub fn trusted(&self, folder: &Path) -> bool {
        let folder = normal(folder);
        self.list.iter().any(|t| folder.starts_with(t)) || claude_trusts(&folder)
    }

    pub fn trust(&mut self, folder: &Path) -> std::io::Result<()> {
        let folder = normal(folder).display().to_string();
        if !self.list.contains(&folder) {
            self.list.push(folder);
        }
        let body = serde_json::to_vec_pretty(&self.list).unwrap_or_default();
        let tmp = self.path.with_extension("json.tmp");
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &self.path)
    }
}

fn normal(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Claude Code's own record (`~/.claude.json`, or in `CLAUDE_CONFIG_DIR`).
fn claude_trusts(folder: &Path) -> bool {
    let file = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) => PathBuf::from(d).join(".claude.json"),
        None => match std::env::home_dir() {
            Some(h) => h.join(".claude.json"),
            None => return false,
        },
    };
    let Some(v) = std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return false;
    };
    folder
        .ancestors()
        .any(|a| v["projects"][a.display().to_string()]["hasTrustDialogAccepted"] == true)
}

/// The card shown in the chat until the person answers.
pub fn prompt(folder: &str, agent: &str) -> TerminalPrompt {
    TerminalPrompt {
        question: QUESTION.into(),
        detail: vec![
            folder.to_string(),
            format!(
                "{agent} will be able to read, edit and run files here. Only trust a folder whose code you created or know."
            ),
        ],
        options: vec![
            PromptOption { key: YES.into(), label: "Yes, I trust this folder".into() },
            PromptOption { key: NO.into(), label: "No, don't start".into() },
        ],
        selected: 0,
    }
}

/// Asked before an agent starts in the home folder itself: agents index the
/// folder they start in, and from home that walks into Photos, Music,
/// Documents and Downloads, so macOS asks for each, naming Commonshell.
pub const HOME_QUESTION: &str = "Start in your home folder?";
/// Picked in the app, which opens a new tab in a folder the person types;
/// never sent to [`crate::Manager::answer`].
pub const HOME_FOLDER: &str = "folder";
pub const HOME_ONCE: &str = "here";
pub const HOME_ALWAYS: &str = "always";

/// Whether `folder` is the home folder itself (not a folder inside it).
pub fn is_home(folder: &Path) -> bool {
    std::env::home_dir().is_some_and(|h| normal(folder) == normal(&h))
}

/// The card shown instead of starting an agent in the home folder.
pub fn home_prompt(agent: &str) -> TerminalPrompt {
    TerminalPrompt {
        question: HOME_QUESTION.into(),
        detail: vec![format!(
            "{agent} reads the folder it starts in. From your home folder that includes Photos, Music, Documents and Downloads, and macOS will ask Commonshell for access to each. A project folder needs none of that."
        )],
        options: vec![
            PromptOption { key: HOME_FOLDER.into(), label: "Open a project folder instead".into() },
            PromptOption { key: HOME_ONCE.into(), label: "Start here this time".into() },
            PromptOption { key: HOME_ALWAYS.into(), label: "Always start agents in my home folder".into() },
        ],
        selected: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusting_a_folder_covers_what_is_inside_and_is_kept() {
        let state = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let inner = work.path().join("app");
        std::fs::create_dir(&inner).unwrap();
        let mut f = Folders::open(state.path());
        assert!(!f.trusted(&inner));
        f.trust(work.path()).unwrap();
        assert!(f.trusted(&inner));
        assert!(Folders::open(state.path()).trusted(work.path()), "kept across restarts");
        assert!(!Folders::open(state.path()).trusted(state.path()));
    }

    #[test]
    fn only_the_home_folder_itself_is_home() {
        let home = std::env::home_dir().unwrap();
        assert!(is_home(&home));
        assert!(!is_home(&home.join("Desktop")));
        assert!(!is_home(Path::new("/")));
    }
}
