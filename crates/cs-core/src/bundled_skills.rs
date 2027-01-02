//! Commonshell's own Agent Skills (`skills/` at the repo root, agentskills.io
//! format), embedded in the binary and installed where coding agents look
//! for them: `~/.claude/skills` (Claude Code), `~/.kiro/skills` (Kiro) and
//! `~/.agents/skills` (Codex and other agents that read the shared folder).
//!
//! A copy is Commonshell's when its `SKILL.md` says `managed-by: commonshell`
//! in its `metadata`. Commonshell updates its own copies, and only while each
//! file still matches one Commonshell shipped ([`SHIPPED`]): a copy the person
//! edited, or a skill of the same name someone else wrote, is left alone
//! unless forced.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

/// Every file of every skill, as `(skill/relative path, text)`.
macro_rules! files {
    ($($p:literal),* $(,)?) => { &[$(($p, include_str!(concat!("../../../skills/", $p)))),*] };
}

pub const FILES: &[(&str, &str)] = files![
    "cs-spec-testing/SKILL.md",
    "cs-spec-testing/references/case-template.md",
    "cs-spec-testing/references/coverage-report.md",
    "cs-web-testing/SKILL.md",
    "cs-web-testing/references/web-recipes.md",
    "cs-selenium-testing/SKILL.md",
    "cs-selenium-testing/references/commands.md",
    "cs-selenium-testing/references/locators.md",
    "cs-appium-testing/SKILL.md",
    "cs-appium-testing/references/phone-commands.md",
    "cs-appium-testing/references/setup.md",
];

/// SHA-256 of every file of every version Commonshell has shipped, as
/// `(skill, version, relative path, hash)`. A copy whose files all appear here
/// is unedited, so it can be updated. Append when a skill changes (with a new
/// `version` in its metadata); never change or remove a line of a released
/// version. The `shipped_hashes_cover_every_file` test prints missing lines.
pub const SHIPPED: &[(&str, u32, &str, &str)] = &[
    ("cs-spec-testing", 1, "SKILL.md", "9905bde8784eeb5f66e30e7fd92c3d3ebaed3d806ef2a1ddbbc78f65db868f1f"),
    ("cs-spec-testing", 1, "references/case-template.md", "8e0de6fe14a82301ab20c33225f9796df3ca5a2c7328e16d88fda652b77cbc0a"),
    ("cs-spec-testing", 1, "references/coverage-report.md", "42e071dd10273cfe51e51c3b407c070fe30353160db7b17ba47656d108f43edf"),
    ("cs-web-testing", 1, "SKILL.md", "237886b23230a4623193d2d71121422c82335e89ee8f8cfaa485d921594942e8"),
    ("cs-web-testing", 1, "references/web-recipes.md", "7d57773ef7a3da5072958d2424c37ead952ad46072bb7fa8e3ab5efa91f4107a"),
    ("cs-selenium-testing", 1, "SKILL.md", "79eac3626986716bb30d7f69812dcf62855a75b742535271ce551e74fe02db68"),
    ("cs-selenium-testing", 1, "references/commands.md", "df2b87a64f88f11b0c90b5415f3c716d2ed8329af2a732ad92ce4d90134bc96a"),
    ("cs-selenium-testing", 1, "references/locators.md", "008a8f2b556515b62787dd9bc76bd2edc0e446980a98a67045638fb3860fb114"),
    ("cs-appium-testing", 1, "SKILL.md", "0cf4c1b67655365dddd1cdc32e597ce934d5aa95aaccaba28eb177995fc4bf70"),
    ("cs-appium-testing", 1, "references/phone-commands.md", "510842c85863ae7522517d4ba788e1a866859312f33e2d1e42aa5bfd65485f61"),
    ("cs-appium-testing", 1, "references/setup.md", "18976e5139f0ccc1a8e9c02dc7f336cdeab3feb589dc7305149d74deb79e64f8"),
    // Version 2: `cs test --target`, and the iOS switch and keyboard fixes in the runner.
    ("cs-spec-testing", 2, "SKILL.md", "ae1dc48e5269bf91583ebd48df8391c44aaf607c1e22769c4b2da0e522a89905"),
    ("cs-spec-testing", 2, "references/case-template.md", "8e0de6fe14a82301ab20c33225f9796df3ca5a2c7328e16d88fda652b77cbc0a"),
    ("cs-spec-testing", 2, "references/coverage-report.md", "42e071dd10273cfe51e51c3b407c070fe30353160db7b17ba47656d108f43edf"),
    ("cs-web-testing", 2, "SKILL.md", "6d34a908e97c19de4ef6e698a27aae5e8d63e0175cdb7116f07463d21aebbb72"),
    ("cs-web-testing", 2, "references/web-recipes.md", "debe71632a660c4b872ffc3f5cc63e404e9af1db0938d0b3bb10713abdb528f4"),
    ("cs-selenium-testing", 2, "SKILL.md", "aaef72f1c748e647a9e1f9e1cc6ccfea47b05e275a2b1659068b9bb44a8de896"),
    ("cs-selenium-testing", 2, "references/commands.md", "df2b87a64f88f11b0c90b5415f3c716d2ed8329af2a732ad92ce4d90134bc96a"),
    ("cs-selenium-testing", 2, "references/locators.md", "008a8f2b556515b62787dd9bc76bd2edc0e446980a98a67045638fb3860fb114"),
    ("cs-appium-testing", 2, "SKILL.md", "7638669e6388118729200cf68a899b0e8929a49f78d7cdf83d9a9d4d4eebb461"),
    ("cs-appium-testing", 2, "references/phone-commands.md", "13d53743d5093d3ddfc4449fd984064b289fb95b29e61de5b644d8825f7d4851"),
    ("cs-appium-testing", 2, "references/setup.md", "18976e5139f0ccc1a8e9c02dc7f336cdeab3feb589dc7305149d74deb79e64f8"),
    ("cs-web-testing", 3, "SKILL.md", "4440ead3a889bc435083f626517965bcefe6d5c13e345d0477902f17e3f7c213"),
    ("cs-web-testing", 3, "references/web-recipes.md", "debe71632a660c4b872ffc3f5cc63e404e9af1db0938d0b3bb10713abdb528f4"),
    ("cs-selenium-testing", 3, "SKILL.md", "33b4e88310c12268de012e36c35997f211c7e8db766e2efe5d788f506d4cbef1"),
    ("cs-selenium-testing", 3, "references/commands.md", "df2b87a64f88f11b0c90b5415f3c716d2ed8329af2a732ad92ce4d90134bc96a"),
    ("cs-selenium-testing", 3, "references/locators.md", "008a8f2b556515b62787dd9bc76bd2edc0e446980a98a67045638fb3860fb114"),
    ("cs-web-testing", 4, "SKILL.md", "c18d218dcd362d2f71aa86e8afe335af985886acc232d2eac70a49b4e5d4e175"),
    ("cs-web-testing", 4, "references/web-recipes.md", "debe71632a660c4b872ffc3f5cc63e404e9af1db0938d0b3bb10713abdb528f4"),
    ("cs-web-testing", 5, "SKILL.md", "3bebd6ecfb2cccb672dcd64e5e8903cbeffb42ce70bbef0550b1ed2d8dbd3d39"),
    ("cs-web-testing", 5, "references/web-recipes.md", "debe71632a660c4b872ffc3f5cc63e404e9af1db0938d0b3bb10713abdb528f4"),
    ("cs-spec-testing", 3, "SKILL.md", "8dc13709005446ffeabe88ee810b08346025da564cd1766f2ea131fe6f1597d0"),
    ("cs-spec-testing", 3, "references/case-template.md", "8e0de6fe14a82301ab20c33225f9796df3ca5a2c7328e16d88fda652b77cbc0a"),
    ("cs-spec-testing", 3, "references/coverage-report.md", "42e071dd10273cfe51e51c3b407c070fe30353160db7b17ba47656d108f43edf"),
    ("cs-selenium-testing", 4, "SKILL.md", "96d00e030a9298c6764538638ca3ecde16c592f4b8bf587f673746181aa30d3e"),
    ("cs-appium-testing", 3, "SKILL.md", "e964dd78e32677097e67d3be5c3185d7b5592da53a0b978b1d253bda40aa3932"),
    ("cs-appium-testing", 3, "references/phone-commands.md", "13d53743d5093d3ddfc4449fd984064b289fb95b29e61de5b644d8825f7d4851"),
    ("cs-appium-testing", 3, "references/setup.md", "18976e5139f0ccc1a8e9c02dc7f336cdeab3feb589dc7305149d74deb79e64f8"),
    ("cs-selenium-testing", 4, "references/commands.md", "df2b87a64f88f11b0c90b5415f3c716d2ed8329af2a732ad92ce4d90134bc96a"),
    ("cs-selenium-testing", 4, "references/locators.md", "008a8f2b556515b62787dd9bc76bd2edc0e446980a98a67045638fb3860fb114"),
];

/// The value `metadata.managed-by` holds in Commonshell's skills.
pub const MANAGER: &str = "commonshell";

/// One embedded skill.
#[derive(Debug, Clone)]
pub struct Skill {
    pub name: &'static str,
    pub description: String,
    pub version: u32,
    /// `(path inside the skill folder, text)`.
    pub files: Vec<(&'static str, &'static str)>,
}

/// The embedded skills, in the order of [`FILES`].
pub fn skills() -> Vec<Skill> {
    let mut out: Vec<Skill> = Vec::new();
    for (path, text) in FILES {
        let (name, rel) = path.split_once('/').expect("skill/file");
        if out.last().is_none_or(|s| s.name != name) {
            out.push(Skill { name, description: String::new(), version: 0, files: Vec::new() });
        }
        let skill = out.last_mut().expect("just pushed");
        if rel == "SKILL.md" {
            let fm = Frontmatter::parse(text);
            skill.description = fm.description.unwrap_or_default();
            skill.version = fm.version.unwrap_or(0);
        }
        skill.files.push((rel, text));
    }
    out
}

/// The few frontmatter fields this module needs.
#[derive(Debug, Default, PartialEq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub managed_by: Option<String>,
    pub version: Option<u32>,
}

impl Frontmatter {
    /// Read the YAML block between the first two `---` lines, line by line:
    /// top-level `name`/`description`, and `managed-by`/`version` under `metadata`.
    pub fn parse(text: &str) -> Self {
        let mut fm = Self::default();
        let mut lines = text.lines();
        if lines.next().map(str::trim_end) != Some("---") {
            return fm;
        }
        let mut in_metadata = false;
        for line in lines {
            if line.trim_end() == "---" {
                break;
            }
            let indented = line.starts_with(' ') || line.starts_with('\t');
            let Some((key, value)) = line.trim().split_once(':') else { continue };
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
            if !indented {
                in_metadata = key == "metadata";
                match key {
                    "name" => fm.name = Some(value),
                    "description" => fm.description = Some(value),
                    _ => {}
                }
            } else if in_metadata {
                match key {
                    "managed-by" => fm.managed_by = Some(value),
                    "version" => fm.version = value.parse().ok(),
                    _ => {}
                }
            }
        }
        fm
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// What is in a skill's folder, compared with the embedded version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No folder, or an empty one.
    Missing,
    /// Commonshell's, identical to the embedded version.
    Current,
    /// Commonshell's, an older version nobody edited: safe to update.
    Older,
    /// Commonshell's, from a newer Commonshell: left alone.
    Newer,
    /// Commonshell's, but a file differs from every version shipped (or was added).
    Edited,
    /// A skill of the same name that Commonshell didn't write.
    Foreign,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "not installed",
            Self::Current => "up to date",
            Self::Older => "older version",
            Self::Newer => "newer version",
            Self::Edited => "edited by you",
            Self::Foreign => "not Commonshell's",
        }
    }
}

/// Every file under `dir`, as paths relative to it ('/'-separated).
fn files_in(dir: &Path) -> Result<Vec<String>> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            if name == ".DS_Store" {
                continue;
            }
            if entry.file_type()?.is_dir() {
                walk(root, &path, out)?;
            } else {
                let rel = path.strip_prefix(root).expect("under root");
                out.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if dir.is_dir() {
        walk(dir, dir, &mut out)?;
    }
    out.sort();
    Ok(out)
}

/// `(skill, version, relative path, sha256)` of shipped files, as in [`SHIPPED`].
pub type Shipped = [(&'static str, u32, &'static str, &'static str)];

/// Whether `rel` with this text is a file of some version Commonshell shipped.
fn shipped(skill: &Skill, known: &Shipped, rel: &str, bytes: &[u8]) -> bool {
    let hash = sha256_hex(bytes);
    known.iter().any(|(s, _, p, h)| *s == skill.name && *p == rel && *h == hash)
        // The embedded files count even before their line is added to SHIPPED.
        || skill.files.iter().any(|(p, t)| *p == rel && t.as_bytes() == bytes)
}

/// The state of `skill` in `dir/<name>`.
pub fn state(dir: &Path, skill: &Skill) -> Result<State> {
    state_with(dir, skill, SHIPPED)
}

fn state_with(dir: &Path, skill: &Skill, known: &Shipped) -> Result<State> {
    let folder = dir.join(skill.name);
    let present = files_in(&folder)?;
    if present.is_empty() {
        return Ok(State::Missing);
    }
    let Ok(md) = std::fs::read_to_string(folder.join("SKILL.md")) else {
        // Someone's files under our name, without a SKILL.md.
        return Ok(State::Foreign);
    };
    let fm = Frontmatter::parse(&md);
    if fm.managed_by.as_deref() != Some(MANAGER) {
        return Ok(State::Foreign);
    }
    // A later Commonshell's files are unknown here: never downgrade them.
    if fm.version.unwrap_or(0) > skill.version {
        return Ok(State::Newer);
    }
    let mut same = present.len() == skill.files.len();
    for rel in &present {
        let bytes = std::fs::read(folder.join(rel))?;
        if !shipped(skill, known, rel, &bytes) {
            return Ok(State::Edited);
        }
        same &= skill.files.iter().any(|(p, t)| p == rel && t.as_bytes() == bytes.as_slice());
    }
    Ok(if same { State::Current } else { State::Older })
}

/// What [`install_in`] did with one skill in one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub dir: PathBuf,
    pub name: &'static str,
    /// The state before; `Missing`/`Older` (or anything, forced) were written.
    pub before: State,
    pub written: bool,
}

impl Outcome {
    pub fn describe(&self) -> String {
        let folder = self.dir.join(self.name);
        let what = match (self.before, self.written) {
            (State::Missing, true) => "installed",
            (State::Older, true) => "updated",
            (_, true) => "replaced (forced)",
            (State::Current, false) => "up to date",
            (State::Newer, false) => "kept: written by a newer Commonshell",
            (State::Edited, false) => "kept: you edited it (use --force to replace it)",
            (State::Foreign, false) => "kept: not Commonshell's (use --force to replace it)",
            (_, false) => "unchanged",
        };
        format!("{}: {what}", folder.display())
    }
}

/// Write `text` to `path` atomically (no agent ever reads half a file).
fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let dir = path.parent().context("no parent folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let name = path.file_name().context("no file name")?.to_string_lossy();
    let tmp = dir.join(format!(".{name}.cs-tmp"));
    std::fs::write(&tmp, text).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("write {}", path.display()))
}

/// Install every embedded skill into `dir` (a skills folder such as
/// `~/.claude/skills`): new ones, and updates of Commonshell's own unedited
/// copies. With `force`, also replaces edited or foreign ones.
pub fn install_in(dir: &Path, force: bool) -> Result<Vec<Outcome>> {
    install_with(dir, &skills(), SHIPPED, force)
}

fn install_with(dir: &Path, skills: &[Skill], known: &Shipped, force: bool) -> Result<Vec<Outcome>> {
    let mut out = Vec::new();
    for skill in skills {
        let before = state_with(dir, skill, known)?;
        let write = matches!(before, State::Missing | State::Older) || (force && before != State::Current);
        if write {
            let folder = dir.join(skill.name);
            let ours: BTreeSet<&str> = skill.files.iter().map(|(p, _)| *p).collect();
            // Files of an older version that this one no longer has.
            if before == State::Older {
                for rel in files_in(&folder)? {
                    if !ours.contains(rel.as_str()) {
                        std::fs::remove_file(folder.join(&rel))?;
                    }
                }
            }
            for (rel, text) in &skill.files {
                write_atomic(&folder.join(rel), text)?;
            }
        }
        out.push(Outcome { dir: dir.to_path_buf(), name: skill.name, before, written: write });
    }
    Ok(out)
}

/// The skills folders of the agents Commonshell runs, under `home`.
pub fn agent_dirs(home: &Path) -> Vec<PathBuf> {
    [".claude/skills", ".kiro/skills", ".agents/skills"].iter().map(|d| home.join(d)).collect()
}

/// `$HOME`.
pub fn home() -> Result<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from).context("HOME isn't set")
}

/// Install into every agent's skills folder under `home`. A folder that
/// fails doesn't stop the others; its error is returned with the outcomes.
pub fn install_for_agents(home: &Path, force: bool) -> (Vec<Outcome>, Vec<anyhow::Error>) {
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for dir in agent_dirs(home) {
        match install_in(&dir, force) {
            Ok(o) => done.extend(o),
            Err(e) => errors.push(e.context(format!("installing skills in {}", dir.display()))),
        }
    }
    (done, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str) -> Skill {
        skills().into_iter().find(|s| s.name == name).unwrap()
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn every_skill_has_valid_frontmatter() {
        let all = skills();
        assert_eq!(
            all.iter().map(|s| s.name).collect::<Vec<_>>(),
            ["cs-spec-testing", "cs-web-testing", "cs-selenium-testing", "cs-appium-testing"]
        );
        for s in &all {
            let (_, md) = s.files.iter().find(|(p, _)| *p == "SKILL.md").expect("SKILL.md");
            let fm = Frontmatter::parse(md);
            let name = fm.name.as_deref().unwrap_or_default();
            assert_eq!(name, s.name, "frontmatter name must match the folder");
            assert!(!name.is_empty() && name.len() <= 64, "{name}: 1 to 64 characters");
            assert!(
                name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                    && !name.starts_with('-')
                    && !name.ends_with('-')
                    && !name.contains("--"),
                "{name}: lowercase letters, digits and single hyphens"
            );
            let d = fm.description.as_deref().unwrap_or_default();
            assert!(!d.is_empty() && d.chars().count() <= 1024, "{name}: description 1 to 1024 characters");
            assert!(d.starts_with("Use "), "{name}: the description says when to use it");
            // A plain YAML scalar: these would end or change it.
            assert!(!d.contains(": ") && !d.contains(" #") && !d.starts_with(['"', '\'', '[', '{', '&', '*', '!', '|', '>', '%', '@', '`']), "{name}: description must be a plain YAML scalar");
            assert_eq!(fm.managed_by.as_deref(), Some(MANAGER), "{name}: metadata.managed-by");
            assert!(s.version >= 1, "{name}: metadata.version");
            // Short SKILL.md; the long material goes in references/.
            assert!(md.lines().count() <= 120, "{name}: SKILL.md is {} lines; move detail to references/", md.lines().count());
            // Every relative link points at a file of some skill.
            for link in md.split("](").skip(1).filter_map(|r| r.split(')').next()) {
                if link.starts_with("http") {
                    continue;
                }
                let target = Path::new(s.name).join(link);
                let target: PathBuf = target.components().fold(PathBuf::new(), |mut p, c| {
                    if c == std::path::Component::ParentDir { p.pop(); } else { p.push(c); }
                    p
                });
                let target = target.to_string_lossy().replace('\\', "/");
                assert!(FILES.iter().any(|(p, _)| *p == target), "{name}: broken link {link}");
            }
        }
    }

    #[test]
    fn every_file_in_the_skills_folder_is_embedded() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
        let mut on_disk = Vec::new();
        for entry in std::fs::read_dir(&root).unwrap() {
            let dir = entry.unwrap().path();
            if dir.is_dir() {
                let name = dir.file_name().unwrap().to_string_lossy().into_owned();
                on_disk.extend(files_in(&dir).unwrap().into_iter().map(|f| format!("{name}/{f}")));
            }
        }
        on_disk.sort();
        let mut embedded: Vec<String> = FILES.iter().map(|(p, _)| p.to_string()).collect();
        embedded.sort();
        assert_eq!(on_disk, embedded, "add new skill files to FILES (and remove deleted ones)");
    }

    #[test]
    fn shipped_hashes_cover_every_file() {
        let mut missing = Vec::new();
        for s in skills() {
            for (rel, text) in &s.files {
                let hash = sha256_hex(text.as_bytes());
                let same_version: Vec<_> =
                    SHIPPED.iter().filter(|(n, v, p, _)| *n == s.name && *v == s.version && p == rel).collect();
                if !same_version.iter().any(|(.., h)| *h == hash) {
                    missing.push(format!("    (\"{}\", {}, \"{rel}\", \"{hash}\"),", s.name, s.version));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "skills changed: add these lines to SHIPPED (and, if that version was released, bump `version` in the SKILL.md metadata first):\n{}",
            missing.join("\n")
        );
        // A released version's file has one content.
        let mut seen = BTreeSet::new();
        for (n, v, p, _) in SHIPPED {
            assert!(seen.insert((n, v, p)), "{n} v{v} {p} has two hashes in SHIPPED; bump the version instead");
        }
    }

    #[test]
    fn parses_frontmatter() {
        let fm = Frontmatter::parse(
            "---\nname: x\ndescription: Use it\nmetadata:\n  managed-by: commonshell\n  version: \"3\"\nother: y\n---\n# x\nversion: 9\n",
        );
        assert_eq!(
            fm,
            Frontmatter {
                name: Some("x".into()),
                description: Some("Use it".into()),
                managed_by: Some("commonshell".into()),
                version: Some(3)
            }
        );
        assert_eq!(Frontmatter::parse("# no frontmatter"), Frontmatter::default());
    }

    #[test]
    fn a_fresh_install_writes_every_skill_and_is_then_up_to_date() {
        let home = tempfile::tempdir().unwrap();
        let (done, errors) = install_for_agents(home.path(), false);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(done.len(), 3 * skills().len());
        assert!(done.iter().all(|o| o.written && o.before == State::Missing));
        for dir in agent_dirs(home.path()) {
            for s in skills() {
                for (rel, text) in &s.files {
                    assert_eq!(read(&dir.join(s.name).join(rel)), *text);
                }
                assert_eq!(state(&dir, &s).unwrap(), State::Current);
            }
            // No temporary files left behind.
            assert!(files_in(&dir).unwrap().iter().all(|f| !f.contains(".cs-tmp")));
        }
        let (again, _) = install_for_agents(home.path(), false);
        assert!(again.iter().all(|o| !o.written && o.before == State::Current));
    }

    /// A made-up skill in two versions; v1's hashes are "shipped".
    fn demo(version: u32) -> Skill {
        let md1 = "---\nname: cs-demo\ndescription: Use it\nmetadata:\n  managed-by: commonshell\n  version: \"1\"\n---\nv1\n";
        let md2 = "---\nname: cs-demo\ndescription: Use it\nmetadata:\n  managed-by: commonshell\n  version: \"2\"\n---\nv2\n";
        let files = match version {
            1 => vec![("SKILL.md", md1), ("references/old.md", "dropped in v2\n")],
            _ => vec![("SKILL.md", md2), ("references/new.md", "added in v2\n")],
        };
        Skill { name: "cs-demo", description: "Use it".into(), version, files }
    }

    fn demo_shipped() -> Vec<(&'static str, u32, &'static str, &'static str)> {
        demo(1)
            .files
            .iter()
            .map(|(p, t)| ("cs-demo", 1, *p, &*Box::leak(sha256_hex(t.as_bytes()).into_boxed_str())))
            .collect()
    }

    #[test]
    fn our_own_older_copy_is_updated() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/skills");
        let known = demo_shipped();
        install_with(&dir, &[demo(1)], &known, false).unwrap();
        assert_eq!(state_with(&dir, &demo(2), &known).unwrap(), State::Older);
        let out = install_with(&dir, &[demo(2)], &known, false).unwrap();
        assert_eq!((out[0].before, out[0].written), (State::Older, true));
        assert!(out[0].describe().ends_with("updated"));
        let folder = dir.join("cs-demo");
        assert_eq!(files_in(&folder).unwrap(), ["SKILL.md", "references/new.md"], "v1's dropped file is gone");
        assert!(read(&folder.join("SKILL.md")).contains("v2"));
        assert_eq!(state_with(&dir, &demo(2), &known).unwrap(), State::Current);
    }

    #[test]
    fn an_edited_older_copy_is_kept_unless_forced() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/skills");
        let known = demo_shipped();
        install_with(&dir, &[demo(1)], &known, false).unwrap();
        let old = dir.join("cs-demo/references/old.md");
        std::fs::write(&old, "my change\n").unwrap();
        let out = install_with(&dir, &[demo(2)], &known, false).unwrap();
        assert_eq!((out[0].before, out[0].written), (State::Edited, false));
        assert_eq!(read(&old), "my change\n");
        assert!(!dir.join("cs-demo/references/new.md").exists());
        let out = install_with(&dir, &[demo(2)], &known, true).unwrap();
        assert_eq!((out[0].before, out[0].written), (State::Edited, true));
        assert!(read(&dir.join("cs-demo/SKILL.md")).contains("v2"));
        assert_eq!(read(&old), "my change\n", "forcing writes our files, never deletes the person's");
    }

    #[test]
    fn known_files_are_recognised_by_their_hash() {
        let known = demo_shipped();
        let v2 = demo(2);
        assert!(shipped(&v2, &known, "references/old.md", b"dropped in v2\n"), "a v1 file, by hash");
        assert!(shipped(&v2, &[], "SKILL.md", v2.files[0].1.as_bytes()), "the embedded text always counts");
        assert!(!shipped(&v2, &known, "SKILL.md", b"mine"));
        assert!(!shipped(&v2, &known, "notes.md", b"dropped in v2\n"), "the path counts too");
    }

    #[test]
    fn a_copy_from_a_newer_commonshell_is_kept() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/skills");
        let known = demo_shipped();
        install_with(&dir, &[demo(2)], &known, false).unwrap();
        let out = install_with(&dir, &[demo(1)], &known, false).unwrap();
        assert_eq!((out[0].before, out[0].written), (State::Newer, false));
        assert!(read(&dir.join("cs-demo/SKILL.md")).contains("v2"));
    }

    #[test]
    fn a_user_edited_copy_is_never_touched() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".agents/skills");
        install_in(&dir, false).unwrap();
        let s = skill("cs-selenium-testing");
        let md = dir.join(s.name).join("SKILL.md");
        let edited = read(&md).replace("# Selenium IDE", "# My Selenium IDE");
        std::fs::write(&md, &edited).unwrap();
        // A file the person added counts as an edit too.
        let extra = dir.join("cs-spec-testing/references/mine.md");
        std::fs::write(&extra, "my notes").unwrap();
        let out = install_in(&dir, false).unwrap();
        for name in ["cs-selenium-testing", "cs-spec-testing"] {
            let o = out.iter().find(|o| o.name == name).unwrap();
            assert_eq!((o.before, o.written), (State::Edited, false), "{name}");
        }
        assert_eq!(read(&md), edited);
        assert_eq!(read(&extra), "my notes");
    }

    #[test]
    fn a_foreign_skill_of_the_same_name_is_never_touched() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".kiro/skills");
        let theirs = "---\nname: cs-web-testing\ndescription: Use for my own web tests\n---\nMine.\n";
        let md = dir.join("cs-web-testing/SKILL.md");
        std::fs::create_dir_all(md.parent().unwrap()).unwrap();
        std::fs::write(&md, theirs).unwrap();
        // Files without a SKILL.md under one of our names are someone's too.
        let loose = dir.join("cs-appium-testing/notes.txt");
        std::fs::create_dir_all(loose.parent().unwrap()).unwrap();
        std::fs::write(&loose, "x").unwrap();
        let out = install_in(&dir, false).unwrap();
        for name in ["cs-web-testing", "cs-appium-testing"] {
            let o = out.iter().find(|o| o.name == name).unwrap();
            assert_eq!((o.before, o.written), (State::Foreign, false), "{name}");
        }
        assert_eq!(read(&md), theirs);
        assert!(!dir.join("cs-appium-testing/SKILL.md").exists());
        // The others are installed as usual.
        assert_eq!(state(&dir, &skill("cs-spec-testing")).unwrap(), State::Current);
    }

    #[test]
    fn force_replaces_edited_and_foreign_copies() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude/skills");
        install_in(&dir, false).unwrap();
        let s = skill("cs-appium-testing");
        let md = dir.join(s.name).join("SKILL.md");
        std::fs::write(&md, "---\nname: cs-appium-testing\ndescription: mine\n---\n").unwrap();
        assert_eq!(state(&dir, &s).unwrap(), State::Foreign);
        let o = install_in(&dir, true).unwrap().into_iter().find(|o| o.name == s.name).unwrap();
        assert_eq!((o.before, o.written), (State::Foreign, true));
        assert_eq!(state(&dir, &s).unwrap(), State::Current);
        assert!(o.describe().ends_with("replaced (forced)"));
    }
}
