//! Detect the repository and languages of the working directory, so goals
//! pick up repo- and language-scoped patterns.

use std::path::{Path, PathBuf};

use crate::store::GoalContext;

const MARKERS: [(&str, &str); 10] = [
    ("Cargo.toml", "rust"),
    ("tsconfig.json", "typescript"),
    ("package.json", "javascript"),
    ("pyproject.toml", "python"),
    ("requirements.txt", "python"),
    ("go.mod", "go"),
    ("Gemfile", "ruby"),
    ("pom.xml", "java"),
    ("build.gradle.kts", "kotlin"),
    ("Package.swift", "swift"),
];

/// Top of the git repository containing `dir`.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

pub fn detect(dir: &Path) -> GoalContext {
    let Some(root) = repo_root(dir) else {
        return GoalContext::default();
    };
    let mut languages: Vec<String> = Vec::new();
    for (file, lang) in MARKERS {
        if root.join(file).exists() && !languages.iter().any(|l| l == lang) {
            languages.push(lang.to_string());
        }
    }
    // A TypeScript project also has package.json; report it once.
    if languages.iter().any(|l| l == "typescript") {
        languages.retain(|l| l != "javascript");
    }
    GoalContext { repo: root.file_name().map(|n| n.to_string_lossy().into_owned()), languages }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_repo_and_languages() {
        let tmp = std::env::temp_dir().join(format!("cs-ctx-{}", crate::model::new_id()));
        let sub = tmp.join("myrepo/src/deep");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir(tmp.join("myrepo/.git")).unwrap();
        std::fs::write(tmp.join("myrepo/Cargo.toml"), "").unwrap();
        std::fs::write(tmp.join("myrepo/package.json"), "").unwrap();
        std::fs::write(tmp.join("myrepo/tsconfig.json"), "").unwrap();
        let ctx = detect(&sub);
        assert_eq!(ctx.repo.as_deref(), Some("myrepo"));
        assert_eq!(ctx.languages, ["rust", "typescript"]);
        assert!(detect(&tmp).repo.is_none());
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
