//! Keep a .side file one checked step at a time (MCP `side_read`,
//! `side_add_step`, `side_update_step`, `side_remove_step`). A step is run in
//! the microbrowser first and only written when it worked, so a .side file only
//! ever holds steps that were seen to work.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::config::TestConfig;
use super::exec::{ExecResult, exec_step};
use super::side::{SideCommand, SideProject, SideTest};
use super::Live;

fn is_comment(cmd: &SideCommand) -> bool {
    cmd.command.trim().is_empty() || cmd.command.starts_with("//")
}

/// The tests of a .side file, or one test's numbered steps.
pub fn side_read(path: &Path, test: Option<&str>) -> Result<Value> {
    let project = SideProject::load(path)?;
    let steps = |t: &SideTest| -> Vec<Value> {
        t.commands
            .iter()
            .enumerate()
            .map(|(i, c)| json!({"step": i + 1, "command": c.command, "target": c.target, "value": c.value}))
            .collect()
    };
    let tests: Vec<&SideTest> = match test {
        Some(name) => vec![find(&project, name)?],
        None => project.tests.iter().collect(),
    };
    Ok(json!({
        "url": project.url,
        "tests": tests.iter().map(|t| json!({"name": t.name, "steps": steps(t)})).collect::<Vec<_>>(),
    }))
}

fn find<'a>(project: &'a SideProject, name: &str) -> Result<&'a SideTest> {
    project.tests.iter().find(|t| t.name == name).with_context(|| {
        let names: Vec<&str> = project.tests.iter().map(|t| t.name.as_str()).collect();
        format!("no test named {name:?} (tests: {})", names.join(", "))
    })
}

/// Load `path`, or start a new .side file on `url` if there is none.
fn load_or_new(path: &Path, test: &str, url: Option<&str>) -> Result<SideProject> {
    if path.exists() {
        return SideProject::load(path);
    }
    let url = url.context("the .side file doesn't exist yet: give url (the site's base URL) to start it")?;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| test.into());
    let mut project = SideProject::single(&name, url, vec![]);
    project.tests[0].name = test.into();
    Ok(project)
}

/// The test named `name`, added (to the first suite too) if it's new.
fn test_mut<'a>(project: &'a mut SideProject, name: &str) -> &'a mut SideTest {
    if let Some(i) = project.tests.iter().position(|t| t.name == name) {
        return &mut project.tests[i];
    }
    let test = SideTest { name: name.into(), ..Default::default() };
    if let Some(suite) = project.suites.first_mut() {
        suite.tests.push(test.id.clone());
    }
    project.tests.push(test);
    project.tests.last_mut().expect("just pushed")
}

/// Check `cmd` in the microbrowser unless it is a comment. `None` means it worked.
async fn check(cfg: &TestConfig, cmd: &SideCommand, base: &str, live: Option<&Live>) -> Result<Option<ExecResult>> {
    if is_comment(cmd) {
        return Ok(None);
    }
    let base = (!base.is_empty()).then_some(base);
    let out = exec_step(cfg, cmd, base, live).await?;
    Ok((!out.ok).then_some(out))
}

/// Run `cmd` in the microbrowser and, if it worked, add it to `test` in `path`
/// (at step `at`, 1-based, else at the end). Starts the file or test if new.
pub async fn side_add_step(
    cfg: &TestConfig,
    path: &Path,
    test: &str,
    cmd: SideCommand,
    at: Option<usize>,
    url: Option<&str>,
    live: Option<&Live>,
) -> Result<Value> {
    let mut project = load_or_new(path, test, url)?;
    let len = project.tests.iter().find(|t| t.name == test).map_or(0, |t| t.commands.len());
    let index = match at {
        None => len,
        Some(n) if (1..=len + 1).contains(&n) => n - 1,
        Some(n) => bail!("can't add at step {n}: the test has {len} steps (use 1 to {})", len + 1),
    };
    if let Some(failed) = check(cfg, &cmd, &project.url, live).await? {
        return Ok(json!({"added": false, "why": "the step failed in the microbrowser, so it wasn't written; fix it and try again", "result": failed}));
    }
    let saved = json!({"command": cmd.command, "target": cmd.target, "value": cmd.value});
    let steps = {
        let t = test_mut(&mut project, test);
        t.commands.insert(index, cmd);
        t.commands.len()
    };
    project.save(path)?;
    Ok(json!({"added": true, "step": index + 1, "steps": steps, "saved": saved}))
}

/// Run `cmd` and, if it worked, put it in place of step `n` of `test`.
pub async fn side_update_step(cfg: &TestConfig, path: &Path, test: &str, n: usize, cmd: SideCommand, live: Option<&Live>) -> Result<Value> {
    let mut project = SideProject::load(path)?;
    let len = find(&project, test)?.commands.len();
    if !(1..=len).contains(&n) {
        bail!("no step {n}: the test has {len} steps");
    }
    if let Some(failed) = check(cfg, &cmd, &project.url, live).await? {
        return Ok(json!({"updated": false, "why": "the step failed in the microbrowser, so the file wasn't changed", "result": failed}));
    }
    let t = test_mut(&mut project, test);
    let old = std::mem::replace(&mut t.commands[n - 1], cmd);
    project.save(path)?;
    Ok(json!({"updated": true, "step": n, "was": {"command": old.command, "target": old.target, "value": old.value}}))
}

/// Delete step `n` of `test`.
pub fn side_remove_step(path: &Path, test: &str, n: usize) -> Result<Value> {
    let mut project = SideProject::load(path)?;
    let len = find(&project, test)?.commands.len();
    if !(1..=len).contains(&n) {
        bail!("no step {n}: the test has {len} steps");
    }
    let old = test_mut(&mut project, test).commands.remove(n - 1);
    project.save(path)?;
    Ok(json!({"removed": {"step": n, "command": old.command, "target": old.target, "value": old.value}, "steps": len - 1}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn comments_are_added_without_a_browser_and_steps_renumber() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("login.side");
        let cfg = TestConfig::default();
        let add = |c: &str, at| side_add_step(&cfg, &path, "LOGIN-1", SideCommand::new(c, "", ""), at, Some("http://x.test"), None);
        assert!(add("// first", None).await.unwrap()["added"].as_bool().unwrap());
        let r = add("// before", Some(1)).await.unwrap();
        assert_eq!((r["step"].as_u64(), r["steps"].as_u64()), (Some(1), Some(2)));
        assert!(add("// far", Some(9)).await.is_err());
        let read = side_read(&path, Some("LOGIN-1")).unwrap();
        assert_eq!(read["tests"][0]["steps"][1]["command"], "// first");
        assert_eq!(read["url"], "http://x.test");
        let project = SideProject::load(&path).unwrap();
        assert_eq!(project.suites[0].tests, vec![project.tests[0].id.clone()]);

        side_remove_step(&path, "LOGIN-1", 1).unwrap();
        assert_eq!(side_read(&path, Some("LOGIN-1")).unwrap()["tests"][0]["steps"][0]["command"], "// first");
        assert!(side_remove_step(&path, "LOGIN-1", 5).is_err());
        assert!(side_read(&path, Some("nope")).unwrap_err().to_string().contains("LOGIN-1"));
    }

    #[tokio::test]
    async fn a_new_file_needs_a_url() {
        let dir = tempfile::tempdir().unwrap();
        let err = side_add_step(&TestConfig::default(), &dir.path().join("a.side"), "A-1", SideCommand::new("// x", "", ""), None, None, None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("give url"), "{err}");
    }
}
