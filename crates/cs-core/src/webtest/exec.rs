//! Run one .side command, or some JavaScript, in the Commonshell microbrowser
//! on the page as it is (`cs exec-step`, `cs exec-js`, and the MCP tools
//! `exec_step` and `exec_js`). This is how an agent checks a step before it
//! adds it to a .side file.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

use super::runner::{Runner, StepResult};
use super::side::SideCommand;
use super::webdriver::Session;
use super::{Live, microbrowser_session};
use crate::config::{self, TestConfig};

/// What a command or script did, and where the page is now.
#[derive(Debug, Clone, Serialize)]
pub struct ExecResult {
    pub ok: bool,
    pub error: Option<String>,
    pub ms: u64,
    /// The script's return value (`exec_js`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    pub url: String,
    pub title: String,
    /// Console errors and failed requests that appeared while it ran.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub console_errors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub network_failures: Vec<String>,
    /// The locator found nothing: the closest elements, each with a locator that works.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<String>,
    /// After 3 locators in a row found nothing: a screenshot of the page (PNG file).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
}

/// Variables `store` commands set, kept between calls so `${name}` works in the next one.
fn vars_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("exec-vars.json"))
}

fn load_vars() -> HashMap<String, Value> {
    vars_path()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_vars(vars: &HashMap<String, Value>) {
    if let Ok(p) = vars_path() {
        let _ = std::fs::write(p, serde_json::to_vec_pretty(vars).unwrap_or_default());
    }
}

/// The page `open` paths are relative to: `base`, else the page's own origin.
fn base_of(base: Option<&str>, current: &str) -> String {
    if let Some(b) = base.filter(|b| !b.is_empty()) {
        return b.to_string();
    }
    let after_scheme = current.find("://").map_or(0, |i| i + 3);
    let end = current[after_scheme..].find('/').map_or(current.len(), |i| after_scheme + i);
    current[..end].to_string()
}

pub(crate) async fn session(open_url: Option<&str>, live: Option<&Live>) -> Result<Session> {
    microbrowser_session(open_url, live).await.context(
        "no Commonshell microbrowser to run in: open it in the app (Microbrowser → Browse), \
         or start with an open command and a full URL",
    )
}

async fn finish(wd: &Session, ok: bool, error: Option<String>, ms: u64, value: Option<Value>) -> ExecResult {
    ExecResult {
        ok,
        error,
        ms,
        value,
        url: wd.current_url().await.unwrap_or_default(),
        title: wd.title().await.unwrap_or_default(),
        console_errors: vec![],
        network_failures: vec![],
        suggestions: vec![],
        screenshot: None,
    }
}

/// Misses in a row before the screenshot comes too: until then, text is enough.
const MISSES_FOR_PICTURE: u32 = 3;

fn misses_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("exec-misses.json"))
}

/// The locator of `target` found nothing (the runner says `element "…" not found`).
fn missed(target: &str, error: Option<&str>) -> bool {
    !target.trim().is_empty() && error.is_some_and(|e| e.contains("not found") && e.contains(target))
}

/// After a step: count locators in a row that found nothing (a step that
/// worked starts again). On a miss, the closest elements with locators that
/// work, so the step can be fixed from text; on the 3rd miss in a row, a
/// screenshot too, for when the words don't find it.
async fn after_step(wd: &Session, target: &str, ok: bool, error: Option<&str>) -> (Vec<String>, Option<String>) {
    let path = misses_path().ok();
    let count = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| t.trim().parse::<u32>().ok()).unwrap_or(0);
    let miss = !ok && missed(target, error);
    let count = if miss { count + 1 } else if ok { 0 } else { count };
    if let Some(p) = &path {
        let _ = std::fs::write(p, count.to_string());
    }
    if !miss {
        return (vec![], None);
    }
    let words = super::scan::words_of(target);
    let suggestions = if words.is_empty() { vec![] } else { super::scan::closest(wd, &words, 3).await.unwrap_or_default() };
    let screenshot = if count >= MISSES_FOR_PICTURE {
        save_screenshot(wd).await.ok()
    } else {
        None
    };
    (suggestions, screenshot)
}

/// A screenshot `after_step` saved, as base64 PNG (only files it wrote).
pub fn miss_picture(file: &str) -> Option<String> {
    use base64::Engine;
    let dir = config::data_dir().ok()?.join("screenshots").join("exec");
    let path = std::path::Path::new(file);
    if !path.starts_with(&dir) || !path.file_name()?.to_str()?.starts_with("miss-") {
        return None;
    }
    std::fs::read(path).ok().map(|png| base64::engine::general_purpose::STANDARD.encode(png))
}

async fn save_screenshot(wd: &Session) -> Result<String> {
    let dir = config::data_dir()?.join("screenshots").join("exec");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("miss-{}.png", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())));
    std::fs::write(&file, wd.screenshot().await?)?;
    Ok(file.display().to_string())
}

/// What appeared in `after` that wasn't in `before`.
fn new_since(before: &[String], after: Vec<String>) -> Vec<String> {
    after.into_iter().filter(|a| !before.contains(a)).collect()
}

/// Run one .side command (as in a .side file: command, target, value) in the
/// microbrowser. `base` is the URL `open /path` is relative to (the page's
/// origin when not given).
pub async fn exec_step(cfg: &TestConfig, cmd: &SideCommand, base: Option<&str>, live: Option<&Live>) -> Result<ExecResult> {
    let full_url = |s: &str| s.starts_with("http://") || s.starts_with("https://");
    let open_url = match cmd.command.as_str() {
        "open" if full_url(&cmd.target) => Some(cmd.target.clone()),
        _ => base.map(String::from),
    };
    let wd = session(open_url.as_deref(), live).await?;
    let current = wd.current_url().await.unwrap_or_default();
    let shots = config::data_dir()?.join("screenshots").join("exec");
    let mut runner = Runner::new(&wd, &base_of(base, &current), Duration::from_secs(cfg.timeout_secs), &shots)
        .with_vars(load_vars());
    let (console0, network0) = runner.diagnostics().await;
    let StepResult { ok, error, ms, .. } = runner.exec(cmd).await;
    let (console1, network1) = runner.diagnostics().await;
    save_vars(runner.vars());
    let (suggestions, screenshot) = after_step(&wd, &cmd.target, ok, error.as_deref()).await;
    let mut out = finish(&wd, ok, error, ms, None).await;
    out.console_errors = new_since(&console0, console1);
    out.network_failures = new_since(&network0, network1);
    out.suggestions = suggestions;
    out.screenshot = screenshot;
    Ok(out)
}

/// What a test case run with [`exec_test`] did.
#[derive(Debug, Clone, Serialize)]
pub struct ExecTestResult {
    /// Every step that ran passed.
    pub ok: bool,
    /// Steps that ran, numbered from 1 in the order given (comments count, as in a .side file).
    pub steps: Vec<StepResult>,
    /// Steps after a failed one (not verify*) that didn't run.
    pub not_run: usize,
    pub url: String,
    pub title: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub console_errors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub network_failures: Vec<String>,
    /// The failed step's locator found nothing: the closest elements, with locators that work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<String>,
    /// After 3 locators in a row found nothing: a screenshot of the page (PNG file).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
}

/// Run a test case's commands in order in the microbrowser, on the page as it
/// is, as `cs test` runs a .side test: a failed verify* goes on, any other
/// failure stops the case. `store` variables carry over to later steps and calls.
pub async fn exec_test(cfg: &TestConfig, cmds: &[SideCommand], base: Option<&str>, live: Option<&Live>) -> Result<ExecTestResult> {
    anyhow::ensure!(!cmds.is_empty(), "the test case has no steps");
    let full_url = |s: &str| s.starts_with("http://") || s.starts_with("https://");
    let open_url = match cmds.iter().find(|c| !c.command.trim().is_empty() && !c.command.starts_with("//")) {
        Some(c) if c.command == "open" && full_url(&c.target) => Some(c.target.clone()),
        _ => base.map(String::from),
    };
    let wd = session(open_url.as_deref(), live).await?;
    let current = wd.current_url().await.unwrap_or_default();
    let shots = config::data_dir()?.join("screenshots").join("exec");
    let mut runner = Runner::new(&wd, &base_of(base, &current), Duration::from_secs(cfg.timeout_secs), &shots)
        .with_vars(load_vars());
    let (console0, network0) = runner.diagnostics().await;
    let mut steps = vec![];
    let mut not_run = 0;
    let (mut suggestions, mut screenshot) = (vec![], None);
    for (index, cmd) in cmds.iter().enumerate() {
        if cmd.command.trim().is_empty() || cmd.command.starts_with("//") {
            continue;
        }
        if steps.iter().any(|s: &StepResult| !s.ok && !s.command.starts_with("verify")) {
            not_run += 1;
            continue;
        }
        let mut step = runner.exec(cmd).await;
        step.index = index;
        let (found, shot) = after_step(&wd, &cmd.target, step.ok, step.error.as_deref()).await;
        if !found.is_empty() || shot.is_some() {
            (suggestions, screenshot) = (found, shot.or(screenshot));
        }
        steps.push(step);
    }
    let (console1, network1) = runner.diagnostics().await;
    save_vars(runner.vars());
    Ok(ExecTestResult {
        ok: steps.iter().all(|s| s.ok),
        steps,
        not_run,
        url: wd.current_url().await.unwrap_or_default(),
        title: wd.title().await.unwrap_or_default(),
        console_errors: new_since(&console0, console1),
        network_failures: new_since(&network0, network1),
        suggestions,
        screenshot,
    })
}

/// A test case given as JSON: a list of commands, a .side test (`{"name",
/// "commands": [...]}`), or a .side file with one test (or `name` picks one).
pub fn parse_test_case(text: &str, name: Option<&str>) -> Result<Vec<SideCommand>> {
    let v: Value = serde_json::from_str(text).context("the test case is not JSON")?;
    let commands = |v: &Value| -> Result<Vec<SideCommand>> {
        Ok(serde_json::from_value(v.clone()).context("commands must be .side commands ({command, target, value})")?)
    };
    if v.is_array() {
        return commands(&v);
    }
    if let Some(c) = v.get("commands") {
        return commands(c);
    }
    if let Some(tests) = v.get("tests").and_then(Value::as_array) {
        let names: Vec<&str> = tests.iter().filter_map(|t| t["name"].as_str()).collect();
        let test = match name {
            Some(n) => tests.iter().find(|t| t["name"] == n).with_context(|| format!("no test named {n:?} (tests: {})", names.join(", ")))?,
            None if tests.len() == 1 => &tests[0],
            None => anyhow::bail!("this .side file has {} tests; pick one by name ({})", tests.len(), names.join(", ")),
        };
        return commands(&test["commands"]);
    }
    anyhow::bail!("expected a list of commands, a test with commands, or a .side file")
}

/// Forget the variables `store` commands set in earlier exec calls.
pub fn clear_vars() {
    if let Ok(p) = vars_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// A PNG of the microbrowser's page (base64), and its URL and title.
pub async fn page_screenshot(live: Option<&Live>) -> Result<(String, String, String)> {
    use base64::Engine;
    let wd = session(None, live).await?;
    let png = base64::engine::general_purpose::STANDARD.encode(wd.screenshot().await?);
    Ok((png, wd.current_url().await.unwrap_or_default(), wd.title().await.unwrap_or_default()))
}

/// Run JavaScript in the microbrowser's page, as WebDriver's execute: the body
/// of a function, `arguments` are `args`, and its `return` value (a promise is
/// awaited) comes back. A single expression without `return` is returned too.
pub async fn exec_js(script: &str, args: Vec<Value>, live: Option<&Live>) -> Result<ExecResult> {
    let wd = session(None, live).await?;
    let body = js_body(script);
    let started = Instant::now();
    let result = wd.execute(&body, args).await;
    let ms = started.elapsed().as_millis() as u64;
    Ok(match result {
        Ok(v) => finish(&wd, true, None, ms, Some(v)).await,
        Err(e) => finish(&wd, false, Some(format!("{e:#}")), ms, None).await,
    })
}

/// `document.title` → `return (document.title)`; anything with statements runs as written.
fn js_body(script: &str) -> String {
    let s = script.trim().trim_end_matches(';').trim();
    let has_statements = s.contains("return") || s.contains(';') || s.contains('\n');
    if has_statements { script.to_string() } else { format!("return ({s});") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions_are_returned() {
        assert_eq!(js_body("document.title"), "return (document.title);");
        assert_eq!(js_body(" 1 + 2; "), "return (1 + 2);");
        assert_eq!(js_body("return 5"), "return 5");
        assert_eq!(js_body("const a = 1;\nreturn a"), "const a = 1;\nreturn a");
    }

    #[test]
    fn test_cases_come_in_three_shapes() {
        let list = r#"[{"command":"open","target":"/"},{"command":"click","target":"id=go","value":""}]"#;
        let cmds = parse_test_case(list, None).unwrap();
        assert_eq!((cmds.len(), cmds[1].target.as_str()), (2, "id=go"));
        let test = r#"{"name":"t","commands":[{"command":"open","target":"/"}]}"#;
        assert_eq!(parse_test_case(test, None).unwrap().len(), 1);
        let side = r#"{"version":"2.0","tests":[{"name":"A","commands":[{"command":"open"}]},{"name":"B","commands":[]}]}"#;
        assert_eq!(parse_test_case(side, Some("A")).unwrap().len(), 1);
        assert!(parse_test_case(side, None).unwrap_err().to_string().contains("has 2 tests"));
        assert!(parse_test_case(side, Some("C")).is_err());
        assert!(parse_test_case("{}", None).is_err());
    }

    #[tokio::test]
    async fn a_hard_failure_stops_the_case_and_verify_goes_on() {
        let fake = super::super::fake_webdriver::FakeWebDriver::start(|method, path, body| match (method, path) {
            ("POST", "/element") if body["value"].as_str().is_some_and(|v| v.contains("missing")) => {
                Some(serde_json::json!({"error": "no such element", "message": "nothing"}))
            }
            _ => None,
        });
        let wd = Session::attach(&fake.url, "s1").unwrap();
        let shots = tempfile::tempdir().unwrap();
        let mut runner = Runner::new(&wd, "http://shop.test", Duration::from_millis(200), shots.path());
        let a = runner.exec(&SideCommand::new("verifyElementPresent", "id=missing", "")).await;
        let b = runner.exec(&SideCommand::new("click", "id=go", "")).await;
        assert!(!a.ok && b.ok);
    }

    #[test]
    fn only_a_locator_that_found_nothing_is_a_miss() {
        assert!(missed("id=go", Some(r#"element "id=go" not found: no such element"#)));
        assert!(!missed("id=go", Some("assertText: expected \"a\", got \"b\"")));
        assert!(!missed("", Some("not found")));
        assert!(!missed("id=go", None));
    }

    #[test]
    fn open_paths_use_the_page_origin() {
        assert_eq!(base_of(None, "http://127.0.0.1:4731/a/b?c"), "http://127.0.0.1:4731");
        assert_eq!(base_of(Some("https://x.test/app"), "http://other/"), "https://x.test/app");
        assert_eq!(base_of(None, "about:blank"), "about:blank");
    }
}
