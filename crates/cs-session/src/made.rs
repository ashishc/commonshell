//! Files the person made, uploaded or moved in a session's Files panel (here
//! or on a phone). They belong to the session as much as what the agent
//! touched, so the Files panel lists them too (see [`crate::files::touched_with`]).
//! Kept per session in `files-made.json` in the state folder, so they stay
//! listed after a restart and when a closed session is reopened.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// At most this many files per session are remembered (the newest).
const PER_SESSION: usize = 500;

pub struct Made {
    file: PathBuf,
    /// Session id → absolute paths, newest first.
    by_session: HashMap<String, Vec<String>>,
}

impl Made {
    pub fn open(state_dir: &Path) -> Self {
        let file = state_dir.join("files-made.json");
        let by_session = fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { file, by_session }
    }

    pub fn of(&self, id: &str) -> Vec<String> {
        self.by_session.get(id).cloned().unwrap_or_default()
    }

    /// `paths` were made or written by the person: listed first.
    pub fn add(&mut self, id: &str, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let list = self.by_session.entry(id.to_string()).or_default();
        for p in paths {
            list.retain(|x| x != p);
            list.insert(0, p.clone());
        }
        list.truncate(PER_SESSION);
        self.save();
    }

    /// `from` (a file or a folder) is now `to`: what was under it moves, and
    /// `moved` (files the session touched under `from`, at their new place)
    /// are added, so a renamed file stays listed.
    pub fn renamed(&mut self, id: &str, from: &str, to: &str, moved: &[String]) {
        let list = self.by_session.entry(id.to_string()).or_default();
        for p in list.iter_mut() {
            if p == from {
                *p = to.to_string();
            } else if let Some(rest) = p.strip_prefix(&format!("{from}/")) {
                *p = format!("{to}/{rest}");
            }
        }
        self.add(id, moved);
        self.save();
    }

    /// `paths` were deleted: files made here under them are forgotten.
    pub fn deleted(&mut self, id: &str, paths: &[String]) {
        let Some(list) = self.by_session.get_mut(id) else {
            return;
        };
        let before = list.len();
        list.retain(|p| {
            !paths
                .iter()
                .any(|d| p == d || p.starts_with(&format!("{d}/")))
        });
        if list.len() != before {
            self.save();
        }
    }

    fn save(&self) {
        let Ok(bytes) = serde_json::to_vec(&self.by_session) else {
            return;
        };
        if let Some(dir) = self.file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let tmp = self.file.with_extension("json.tmp");
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(&tmp, &self.file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_moves_and_forgets_per_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut m = Made::open(dir.path());
        m.add("s1", &["/w/a.txt".into(), "/w/docs/b.md".into()]);
        m.add("s2", &["/w/other.txt".into()]);
        assert_eq!(m.of("s1"), ["/w/docs/b.md", "/w/a.txt"]);
        m.renamed("s1", "/w/docs", "/w/notes", &["/w/notes/c.rs".into()]);
        assert_eq!(m.of("s1"), ["/w/notes/c.rs", "/w/notes/b.md", "/w/a.txt"]);
        m.deleted("s1", &["/w/notes".into()]);
        assert_eq!(m.of("s1"), ["/w/a.txt"]);
        // Kept across a restart.
        let again = Made::open(dir.path());
        assert_eq!(again.of("s1"), ["/w/a.txt"]);
        assert_eq!(again.of("s2"), ["/w/other.txt"]);
        assert!(again.of("s3").is_empty());
    }
}
