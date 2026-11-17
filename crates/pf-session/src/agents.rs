//! Claude Code agents set up on this Mac, for Settings' "Default agent": the
//! person's own (`~/.claude/agents/*.md`) and those of installed plugins
//! (`<plugin>/agents/*.md`, named `plugin:agent`). The chosen one is passed
//! to new Claude tabs as `--agent` (see `spawn::claude_args_with`).

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Agent {
    /// What `--agent` takes.
    pub name: String,
    pub description: String,
    /// "user", or the plugin it comes with.
    pub source: String,
}

fn claude_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
}

/// The agents on this Mac, sorted by name.
pub fn list() -> Vec<Agent> {
    claude_dir().map(|d| list_in(&d)).unwrap_or_default()
}

pub fn list_in(claude: &Path) -> Vec<Agent> {
    let mut out = read_dir(&claude.join("agents"), None);
    let installed: serde_json::Value = std::fs::read_to_string(claude.join("plugins/installed_plugins.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if let Some(plugins) = installed["plugins"].as_object() {
        for (id, installs) in plugins {
            let plugin = id.split('@').next().unwrap_or(id);
            for install in installs.as_array().into_iter().flatten() {
                if let Some(path) = install["installPath"].as_str() {
                    out.extend(read_dir(&Path::new(path).join("agents"), Some(plugin)));
                }
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

fn read_dir(dir: &Path, plugin: Option<&str>) -> Vec<Agent> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let (name, description) = front_matter(&text);
        let name = name.unwrap_or(stem);
        if name.is_empty() {
            continue;
        }
        out.push(Agent {
            name: match plugin {
                Some(p) => format!("{p}:{name}"),
                None => name,
            },
            description: description.unwrap_or_default(),
            source: plugin.unwrap_or("user").to_string(),
        });
    }
    out
}

/// `name` and `description` from a `---` block at the top.
fn front_matter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let (mut name, mut description) = (None, None);
    for line in lines.take_while(|l| l.trim() != "---") {
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        match key.trim() {
            "name" if !value.is_empty() => name = Some(value),
            "description" if !value.is_empty() => description = Some(value),
            _ => {}
        }
    }
    (name, description)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_persons_agents_and_plugin_agents() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path();
        std::fs::create_dir_all(c.join("agents")).unwrap();
        std::fs::write(
            c.join("agents/reviewer.md"),
            "---\nname: code-reviewer\ndescription: \"Reviews diffs\"\ntools: Read\n---\nYou review code.\n",
        )
        .unwrap();
        std::fs::write(c.join("agents/plain.md"), "No front matter.\n").unwrap();
        std::fs::write(c.join("agents/notes.txt"), "not an agent").unwrap();
        let plugin = c.join("plugins/cache/x/tester/1.0");
        std::fs::create_dir_all(plugin.join("agents")).unwrap();
        std::fs::write(plugin.join("agents/qa.md"), "---\nname: qa\ndescription: Tests\n---\n").unwrap();
        std::fs::write(
            c.join("plugins/installed_plugins.json"),
            serde_json::json!({"version": 2, "plugins": {"tester@x": [{"scope": "user", "installPath": plugin}]}})
                .to_string(),
        )
        .unwrap();
        let names: Vec<(String, String, String)> =
            list_in(c).into_iter().map(|a| (a.name, a.description, a.source)).collect();
        assert_eq!(
            names,
            [
                ("code-reviewer".into(), "Reviews diffs".into(), "user".into()),
                ("plain".into(), String::new(), "user".into()),
                ("tester:qa".into(), "Tests".into(), "tester".into()),
            ]
        );
        assert!(list_in(&c.join("missing")).is_empty());
    }
}
