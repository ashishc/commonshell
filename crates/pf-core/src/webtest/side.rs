//! Selenium IDE `.side` project files (format version 2.0).

use std::path::Path;

use anyhow::{Context, Result};
use rand::RngExt;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SideProject {
    pub id: String,
    pub version: String,
    pub name: String,
    /// Base URL; relative `open` targets resolve against it.
    pub url: String,
    pub tests: Vec<SideTest>,
    pub suites: Vec<SideSuite>,
    pub urls: Vec<String>,
    pub plugins: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SideTest {
    pub id: String,
    pub name: String,
    pub commands: Vec<SideCommand>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SideSuite {
    pub id: String,
    pub name: String,
    pub persist_session: bool,
    pub parallel: bool,
    pub timeout: u64,
    pub tests: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SideCommand {
    pub id: String,
    pub comment: String,
    pub command: String,
    pub target: String,
    /// Alternative locators recorded by Selenium IDE: `[locator, strategy-name]`.
    pub targets: Vec<(String, String)>,
    pub value: String,
}

impl Default for SideProject {
    fn default() -> Self {
        Self {
            id: uuid(),
            version: "2.0".into(),
            name: String::new(),
            url: String::new(),
            tests: Vec::new(),
            suites: Vec::new(),
            urls: Vec::new(),
            plugins: Vec::new(),
        }
    }
}

impl Default for SideTest {
    fn default() -> Self {
        Self { id: uuid(), name: String::new(), commands: Vec::new() }
    }
}

impl Default for SideSuite {
    fn default() -> Self {
        Self {
            id: uuid(),
            name: String::new(),
            persist_session: false,
            parallel: false,
            timeout: 300,
            tests: Vec::new(),
        }
    }
}

impl SideCommand {
    pub fn new(command: &str, target: &str, value: &str) -> Self {
        Self { id: uuid(), command: command.into(), target: target.into(), value: value.into(), ..Default::default() }
    }
}

impl SideProject {
    /// A one-test project with a default suite, as Selenium IDE writes it.
    pub fn single(name: &str, url: &str, commands: Vec<SideCommand>) -> Self {
        let test = SideTest { name: name.into(), commands, ..Default::default() };
        let suite = SideSuite { name: "Default Suite".into(), tests: vec![test.id.clone()], ..Default::default() };
        Self {
            name: name.into(),
            url: url.into(),
            urls: vec![url.into()],
            tests: vec![test],
            suites: vec![suite],
            ..Default::default()
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} is not a valid .side file", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)? + "\n")
            .with_context(|| format!("writing {}", path.display()))
    }
}

/// Random RFC 4122 v4 UUID string.
pub fn uuid() -> String {
    let mut b: [u8; 16] = rand::rng().random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_selenium_ide_output() {
        let raw = r##"{
          "id": "p1", "version": "2.0", "name": "Shop", "url": "https://shop.example.com",
          "tests": [{"id": "t1", "name": "checkout", "commands": [
            {"id": "c1", "comment": "", "command": "open", "target": "/", "targets": [], "value": ""},
            {"id": "c2", "comment": "", "command": "click", "target": "css=#add",
             "targets": [["css=#add", "css:finder"], ["xpath=//button[@id='add']", "xpath:attributes"]], "value": ""}
          ]}],
          "suites": [{"id": "s1", "name": "Default Suite", "persistSession": false, "parallel": false, "timeout": 300, "tests": ["t1"]}],
          "urls": ["https://shop.example.com/"], "plugins": []
        }"##;
        let p: SideProject = serde_json::from_str(raw).unwrap();
        assert_eq!(p.tests[0].commands[1].targets[1].0, "xpath=//button[@id='add']");
        assert_eq!(p.suites[0].tests, ["t1"]);
        // Round-trips with the field names Selenium IDE expects.
        let out = serde_json::to_value(&p).unwrap();
        assert_eq!(out["suites"][0]["persistSession"], false);
    }

    #[test]
    fn builds_single_test_projects() {
        let p = SideProject::single("t", "https://x.test", vec![SideCommand::new("open", "/", "")]);
        assert_eq!(p.suites[0].tests, [p.tests[0].id.clone()]);
        assert_eq!(p.version, "2.0");
        let u = uuid();
        assert_eq!((u.len(), &u[14..15]), (36, "4"));
    }
}
