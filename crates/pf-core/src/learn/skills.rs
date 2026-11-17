//! Proven patterns as Agent Skills (`SKILL.md`, agentskills.io), so any
//! coding agent that reads skills (Claude Code, Codex, OpenCode, Antigravity,
//! Cursor, …) can use them without Commonshell in the loop.
//!
//! Only patterns that have earned it are offered: approved by the person,
//! confident, and used enough. The person reviews the file before it is
//! shared; it is theirs to edit.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::{Pattern, PatternStatus, Scope};

/// Confidence and uses a pattern needs before it is offered as a skill.
pub const MIN_CONFIDENCE: f64 = 0.8;
pub const MIN_USES: i64 = 5;

/// Whether a pattern has earned being a skill.
pub fn ready(p: &Pattern) -> bool {
    p.status == PatternStatus::Approved && p.confidence >= MIN_CONFIDENCE && p.uses >= MIN_USES
}

/// The skill's name: lowercase words joined by hyphens, at most 64 characters.
pub fn name(p: &Pattern) -> String {
    let mut out = String::new();
    for w in p.trigger.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        let w = w.to_ascii_lowercase();
        if out.len() + w.len() + 1 > 64 {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&w);
    }
    if out.is_empty() { format!("pattern-{}", p.id) } else { out }
}

/// The `SKILL.md` text for a pattern.
pub fn skill_md(p: &Pattern) -> String {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut description = format!("Use when {}", one_line(&p.trigger));
    if description.len() > 1024 {
        description.truncate(1021);
        description.push_str("...");
    }
    let scope = match p.scope {
        Scope::Global => String::new(),
        _ => format!("\nApplies to {} `{}`.\n", p.scope.as_str(), p.scope_value),
    };
    format!(
        "---\nname: {}\ndescription: {}\n---\n\n# {}\n\n**When:** {}\n\n**Do:** {}\n{scope}\n_From a pattern Commonshell learned (confidence {:.0}%, used {} times). Edit freely._\n",
        name(p),
        description.replace('\n', " "),
        one_line(&p.trigger),
        p.trigger.trim(),
        p.guidance.trim(),
        p.confidence * 100.0,
        p.uses,
    )
}

/// Write the skill to `<dir>/<name>/SKILL.md`. Refuses a pattern that hasn't
/// earned it unless `force` (the person vouches for it), and an existing
/// skill unless `force`.
pub fn export(p: &Pattern, dir: &Path, force: bool) -> Result<PathBuf> {
    if !force && !ready(p) {
        bail!(
            "pattern {} isn't proven yet (needs approval, {:.0}% confidence and {MIN_USES} uses; it has {:.0}% and {}); use --force to export it anyway",
            p.id,
            MIN_CONFIDENCE * 100.0,
            p.confidence * 100.0,
            p.uses
        );
    }
    let path = dir.join(name(p)).join("SKILL.md");
    if path.exists() && !force {
        bail!("{} already exists; use --force to replace it", path.display());
    }
    std::fs::create_dir_all(path.parent().expect("has a folder"))?;
    std::fs::write(&path, skill_md(p))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learn::Origin;

    fn pattern(confidence: f64, uses: i64, status: PatternStatus) -> Pattern {
        let now = chrono::Utc::now();
        Pattern {
            id: "p1".into(),
            trigger: "testing the shop.example.com checkout".into(),
            guidance: "Wait for #app[data-ready] before clicking Pay.".into(),
            scope: Scope::Site,
            scope_value: "shop.example.com".into(),
            confidence,
            status,
            origin: Origin::Learned,
            source_episode_ids: Vec::new(),
            uses,
            last_used_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn proven_patterns_become_skills() {
        let p = pattern(0.9, 7, PatternStatus::Approved);
        assert!(ready(&p));
        assert_eq!(name(&p), "testing-the-shop-example-com-checkout");
        let md = skill_md(&p);
        assert!(md.starts_with("---\nname: testing-the-shop-example-com-checkout\ndescription: Use when testing the shop.example.com checkout\n---\n"));
        assert!(md.contains("**Do:** Wait for #app[data-ready] before clicking Pay."));
        assert!(md.contains("Applies to site `shop.example.com`."));

        let dir = tempfile::tempdir().unwrap();
        let path = export(&p, dir.path(), false).unwrap();
        assert!(path.ends_with("testing-the-shop-example-com-checkout/SKILL.md"));
        assert!(export(&p, dir.path(), false).is_err(), "won't overwrite without --force");
        assert!(export(&p, dir.path(), true).is_ok());
    }

    #[test]
    fn unproven_patterns_need_force() {
        let dir = tempfile::tempdir().unwrap();
        for p in [
            pattern(0.9, 2, PatternStatus::Approved),
            pattern(0.5, 9, PatternStatus::Approved),
            pattern(0.9, 9, PatternStatus::Pending),
        ] {
            assert!(!ready(&p));
            assert!(export(&p, dir.path(), false).unwrap_err().to_string().contains("isn't proven yet"));
        }
        assert!(export(&pattern(0.5, 1, PatternStatus::Approved), dir.path(), true).is_ok());
    }
}
