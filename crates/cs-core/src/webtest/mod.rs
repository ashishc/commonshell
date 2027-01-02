//! `cs test`: write or load a Selenium IDE test, run it over WebDriver,
//! capture screenshots/console errors/failed requests, optionally have Claude
//! judge the screenshots, and feed the result into the learning loop.

pub mod appium;
pub mod browse;
pub mod cdp;
pub mod driver;
pub mod exec;
pub mod local_relay;
pub mod tunnel_host;
pub mod remote;
#[cfg(test)]
mod fake_webdriver;
pub mod movie;
pub mod runner;
pub mod side;
pub mod scan;
pub mod side_edit;
mod store;
pub mod target;
pub mod webdriver;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use runner::{RunOutcome, StepResult};
pub use store::{SideRunStats, TestRun};
pub use target::{DEFAULT_APPIUM_URL, Target, TargetChoice, TargetKind};

use crate::config::{self, TestConfig};
use crate::learn::{self, EpisodeKind, EpisodeOutcome, LearnReport, MatchContext, NewEpisode, Pattern};
use crate::llm::{BackendKind, JsonRequest, Purpose, Router};
use crate::model::{Outcome, new_id};
use crate::store::Store;
use runner::{Mode, Runner, SUPPORTED, describe_step};
use side::{SideCommand, SideProject};
use webdriver::Session;

#[derive(Debug, Clone)]
pub enum SaveTo {
    /// `<repo>/tests/commonshell/` when inside a git repo, else `~/.commonshell/tests/`.
    Auto,
    Path(PathBuf),
    Never,
}

/// Where live progress goes (the Commonshell app's microbrowser): run start,
/// each step's status, screenshots as frames, run end. JSON events.
#[derive(Clone)]
pub struct Live(pub std::sync::Arc<dyn Fn(serde_json::Value) + Send + Sync>);

/// The running Commonshell app listens here for live test progress (a Unix
/// socket in the data directory, owner-only; no network port).
pub fn live_socket_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("live.sock"))
}

/// Stream to the Commonshell app's microbrowser, if the app is running.
/// Writes are best effort: a closed app never fails a test.
pub fn connect_live() -> Option<Live> {
    use std::io::Write;
    use crate::platform::UnixStream;
    let stream = UnixStream::connect(live_socket_path().ok()?).ok()?;
    let stream = std::sync::Mutex::new(stream);
    Some(Live(std::sync::Arc::new(move |event: serde_json::Value| {
        if let Ok(mut s) = stream.lock() {
            let _ = writeln!(s, "{event}");
        }
    })))
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Live")
    }
}

#[derive(Debug, Clone)]
pub struct TestRequest {
    /// Page to test; required unless `side` is given.
    pub url: Option<String>,
    /// What must be true. Drives test writing and the visual check.
    pub verify: String,
    /// Run an existing .side file instead of writing a test, optionally one named test.
    pub side: Option<(PathBuf, Option<String>)>,
    /// Record the result on this task too.
    pub task_id: Option<String>,
    pub visual: bool,
    pub save: SaveTo,
    pub headed: bool,
    pub reflect: bool,
    /// Working directory used to find the repo for saving.
    pub cwd: PathBuf,
    /// Emulate a phone (390×844, mobile user agent) to test the mobile web.
    pub mobile: bool,
    /// Stream progress to a watcher.
    pub live: Option<Live>,
    /// Where the test runs (`--target`).
    pub target: Target,
    /// With `side`: run only these steps (`--steps`), to check them one at a time.
    pub steps: Option<runner::Steps>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualVerdict {
    pub verdict: String,
    pub issues: Vec<String>,
}

#[derive(Debug)]
pub struct TestReport {
    pub run: TestRun,
    pub plan_backend: Option<BackendKind>,
    pub escalations: Vec<(BackendKind, String)>,
    pub patterns_used: Vec<String>,
    /// Why the visual check didn't run, if it didn't.
    pub visual_skipped: Option<String>,
    pub learning: LearnReport,
}

const SYSTEM_PROMPT: &str = "\
You write Selenium IDE tests (the commands of a .side file) that check whether a web page does what the user asks.

Rules:
- Start with an `open` command for the page URL.
- Locators: prefer `id=...`, or `css=...` using ids, names and data-testid values that appear in the page outline. Use `xpath=` or `linkText=` only when nothing better exists. Never invent elements that are not in the outline unless the page creates them after an interaction.
- Pages often load data asynchronously: before asserting on dynamic content, wait for it (waitForElementVisible, waitForElementPresent, or waitForText).
- Use assert* commands for the checks that decide pass or fail; verify* only for secondary checks.
- Keep the test short and deterministic. `value` is an empty string when a command takes no value.
- Learned patterns come from earlier runs on this site and from the user. Follow them.";

const VISUAL_PROMPT: &str = "\
You review screenshots from an automated web test. Judge whether the page visibly satisfies what the user asked to verify, and look for obvious layout problems: overlapping or cut-off content, unreadable text, missing images, error banners, blank areas where content should be. Answer \"unsure\" if the screenshots can't show it. List concrete issues only.";

#[derive(Debug, Deserialize)]
struct TestPlanOutput {
    name: String,
    commands: Vec<PlannedCommand>,
}

#[derive(Debug, Deserialize)]
struct PlannedCommand {
    command: String,
    target: String,
    value: String,
}

fn plan_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": {"type": "string", "description": "Short test name"},
            "commands": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "enum": SUPPORTED},
                        "target": {"type": "string"},
                        "value": {"type": "string"}
                    },
                    "required": ["command", "target", "value"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["name", "commands"],
        "additionalProperties": false
    })
}

/// Commands that work without a target.
const NO_TARGET: &[&str] = &["echo", "pause", "storeTitle", "executeScript", "runScript"];

fn check_plan(p: &TestPlanOutput) -> Result<()> {
    let Some(first) = p.commands.first() else { bail!("test has no commands") };
    if first.command != "open" {
        bail!("test must start with open, not {}", first.command);
    }
    for c in &p.commands {
        if !SUPPORTED.contains(&c.command.as_str()) {
            bail!("unsupported command {:?}", c.command);
        }
        if c.target.trim().is_empty() && !NO_TARGET.contains(&c.command.as_str()) {
            bail!("{} needs a target", c.command);
        }
    }
    if !p
        .commands
        .iter()
        .any(|c| c.command.starts_with("assert") || c.command.starts_with("verify") || c.command == "waitForText")
    {
        bail!("test checks nothing (no assert/verify command)");
    }
    Ok(())
}

/// Interactive elements and landmarks of the current page, for the test writer.
const OUTLINE_SCRIPT: &str = r#"
const attr = (e, n) => e.getAttribute(n) || undefined;
const pick = e => ({
  tag: e.tagName.toLowerCase(), id: e.id || undefined, name: attr(e, 'name'), type: attr(e, 'type'),
  testid: attr(e, 'data-testid'), aria: attr(e, 'aria-label'), placeholder: attr(e, 'placeholder'), href: attr(e, 'href'),
  text: ((e.innerText || e.value || '').trim().replace(/\s+/g, ' ').slice(0, 60)) || undefined,
});
const els = [...document.querySelectorAll('a,button,input,select,textarea,label,h1,h2,h3,[id],[data-testid],[role=button]')]
  .slice(0, 150).map(pick);
return {title: document.title, url: location.href, elements: els};
"#;

fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or_default().to_lowercase()
}

pub async fn run(store: &mut Store, router: &Router, cfg: &TestConfig, req: &TestRequest) -> Result<Vec<TestReport>> {
    let reports = run_tests(store, router, cfg, req).await?;
    for report in &reports {
        crate::telemetry::record(crate::telemetry::Event::MicrobrowserRun { passed: report.run.status == "pass" });
    }
    Ok(reports)
}

async fn run_tests(store: &mut Store, router: &Router, cfg: &TestConfig, req: &TestRequest) -> Result<Vec<TestReport>> {
    let phone = match &req.target {
        Target::Remote { browser } => {
            // A tab of Chrome on another computer, after the person there clicks Allow.
            let link = remote::connect(&run_name(req)?, browser.as_deref(), remote::allow_timeout(cfg)).await?;
            let session = Session::external(link);
            let result = run_in_session(store, router, cfg, req, &session, Mode::Web).await;
            session.close().await.ok();
            return result;
        }
        Target::Appium(a) => Some(a),
        Target::Microbrowser | Target::Headless => None,
    };
    if matches!(req.target, Target::Microbrowser) {
        // The app owns that browser; leave it open when done.
        let url = match (&req.url, &req.side) {
            (Some(u), _) => Some(u.clone()),
            (None, Some((path, _))) => Some(SideProject::load(path)?.url),
            _ => None,
        };
        let session = microbrowser_session(url.as_deref(), req.live.as_ref()).await?;
        return run_in_session(store, router, cfg, req, &session, Mode::Web).await;
    }
    if let Some(target) = phone {
        // A phone through Appium: no driver to start, only capabilities.
        let caps = target.capabilities(cfg.capabilities.as_ref())?;
        let mode = if appium::is_native(&caps) { Mode::Native } else { Mode::Web };
        if mode == Mode::Native && req.side.is_none() {
            bail!("testing a native app needs a .side file (--side); tests are only written for web pages");
        }
        let session = Session::new(&target.server, caps)
            .await
            .with_context(|| format!("starting an Appium session at {}", target.server))?;
        let result = run_in_session(store, router, cfg, req, &session, mode).await;
        session.close().await.ok();
        return result;
    }
    let driver = driver::start(cfg).await?;
    let caps = driver::capabilities(cfg, &driver.browser, req.headed, req.mobile);
    // `test.capabilities` may describe an Appium app session too.
    let mode = if appium::is_native(&caps) { Mode::Native } else { Mode::Web };
    let session = Session::new(&driver.url, caps).await?;
    let result = run_in_session(store, router, cfg, req, &session, mode).await;
    session.close().await.ok();
    result
}

/// The name the person sees on the extension's Allow page.
fn run_name(req: &TestRequest) -> Result<String> {
    Ok(match &req.side {
        Some((_, Some(name))) => name.clone(),
        Some((path, None)) => {
            let p = SideProject::load(path)?;
            match p.tests.as_slice() {
                [one] => one.name.clone(),
                _ => p.name,
            }
        }
        None => req.verify.clone(),
    })
}

/// Ask the Commonshell app (over the live socket) to open its browser on the
/// site under test, and wait for it.
/// The Commonshell microbrowser's WebDriver session, opening the browser (on
/// `url`) through the app when it isn't open.
pub(crate) async fn microbrowser_session(url: Option<&str>, live: Option<&Live>) -> Result<Session> {
    const GONE: &str = "the shared browser was closed; open it again in Commonshell (Microbrowser → Browse)";
    let shared = match browse::shared() {
        Ok(s) => s,
        Err(e) => open_shared(url, live).await.map_err(|_| e)?,
    };
    let session = Session::attach(&shared.webdriver, &shared.session)?;
    if session.current_url().await.is_ok() {
        return Ok(session);
    }
    // Left over from a browser that's gone (the app restarted): open a new one.
    let _ = std::fs::remove_file(browse::shared_path()?);
    let shared = open_shared(url, live).await.map_err(|_| anyhow::anyhow!(GONE))?;
    let session = Session::attach(&shared.webdriver, &shared.session)?;
    session.current_url().await.map_err(|_| anyhow::anyhow!(GONE))?;
    Ok(session)
}

async fn open_shared(url: Option<&str>, live: Option<&Live>) -> Result<browse::Shared> {
    let live = live.context("the Commonshell app isn't running")?;
    let url = url.context("no URL to open")?;
    (live.0)(serde_json::json!({"type": "open_browser", "url": url}));
    let deadline = std::time::Instant::now() + Duration::from_secs(45);
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if let Ok(s) = browse::shared() {
            return Ok(s);
        }
    }
    bail!("the Commonshell app didn't open its browser")
}

async fn run_in_session(
    store: &mut Store,
    router: &Router,
    cfg: &TestConfig,
    req: &TestRequest,
    wd: &Session,
    mode: Mode,
) -> Result<Vec<TestReport>> {
    let timeout = Duration::from_secs(cfg.timeout_secs);
    let mut reports = Vec::new();

    if let Some((path, only)) = &req.side {
        let project = SideProject::load(path)?;
        let base = req.url.clone().unwrap_or_else(|| project.url.clone());
        let tests: Vec<_> = project.tests.iter().filter(|t| only.as_ref().is_none_or(|n| &t.name == n)).collect();
        if tests.is_empty() {
            bail!("no test named {:?} in {}", only.as_deref().unwrap_or(""), path.display());
        }
        for test in tests.iter().copied() {
            let run_id = new_id();
            let shots = config::data_dir()?.join("screenshots").join(&run_id);
            let outcome =
                Runner::new(wd, &base, timeout, &shots)
                    .in_context(mode)
                    .with_live(req.live.clone(), &run_id)
                    // The microbrowser and your own tab keep the page between runs, so the
                    // selected steps go on from it; a fresh browser replays the steps before.
                    .with_steps(req.steps.clone(), !matches!(req.target, Target::Microbrowser | Target::Remote { .. }))
                    .run(test)
                    .await?;
            let verify = if req.verify.is_empty() {
                format!("test \"{}\" from {}", test.name, path.display())
            } else {
                req.verify.clone()
            };
            reports.push(
                finish(
                    store,
                    router,
                    req,
                    Finished {
                        run_id,
                        url: base.clone(),
                        verify,
                        name: match &req.steps {
                            Some(st) => format!("{} (steps {st})", test.name),
                            None => test.name.clone(),
                        },
                        side_path: Some(path.clone()),
                        outcome,
                        project: None,
                        plan: None,
                    },
                )
                .await?,
            );
            // The extension ended the run (tab closed, stopped): the other tests can't run.
            if wd.ended().is_some() {
                let left = tests.len() - reports.len();
                if left > 0 {
                    eprintln!("Chrome ended the test run, so {left} more test(s) from {} didn't run", path.display());
                }
                break;
            }
        }
        return Ok(reports);
    }

    let url = req.url.clone().context("a URL is required unless --side is given")?;
    if req.verify.trim().is_empty() {
        bail!("say what to verify, e.g. cs test {url} \"the cart total shows $19.99\"");
    }
    wd.goto(&url).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let outline = wd.execute(OUTLINE_SCRIPT, vec![]).await.unwrap_or(Value::Null);

    let host = host_of(&url);
    let ctx = MatchContext { text: format!("{}\n{url}", req.verify), repo: None, languages: Vec::new() };
    let patterns: Vec<Pattern> =
        store.search_patterns(&format!("{} on {host}", req.verify), &ctx, 5)?.into_iter().map(|(p, _)| p).collect();
    let mut user = format!("URL: {url}\nWhat to verify: {}\n\nPage outline:\n{}\n", req.verify, outline);
    if !patterns.is_empty() {
        user.push_str("\nLearned patterns:\n");
        for p in &patterns {
            user.push_str(&format!("- When {}: {}\n", p.trigger, p.guidance));
        }
    }
    let routed = router
        .run::<TestPlanOutput>(
            store,
            &JsonRequest {
                purpose: Purpose::TestPlan,
                system: SYSTEM_PROMPT.into(),
                user,
                schema: plan_schema(),
                max_tokens: 4000,
                images: Vec::new(),
            },
            check_plan,
        )
        .await?;
    let plan = routed.value;
    let commands: Vec<SideCommand> =
        plan.commands.iter().map(|c| SideCommand::new(&c.command, c.target.trim(), &c.value)).collect();
    let project = SideProject::single(plan.name.trim(), &url, commands);

    let run_id = new_id();
    let shots = config::data_dir()?.join("screenshots").join(&run_id);
    let outcome =
        Runner::new(wd, &url, timeout, &shots)
            .in_context(mode)
            .with_live(req.live.clone(), &run_id)
            .run(&project.tests[0])
            .await?;
    reports.push(
        finish(
            store,
            router,
            req,
            Finished {
                run_id,
                url,
                verify: req.verify.clone(),
                name: project.name.clone(),
                side_path: None,
                outcome,
                project: Some(project),
                plan: Some((routed.backend, routed.escalations, patterns.iter().map(|p| p.id.clone()).collect())),
            },
        )
        .await?,
    );
    Ok(reports)
}

struct Finished {
    run_id: String,
    url: String,
    verify: String,
    name: String,
    side_path: Option<PathBuf>,
    outcome: RunOutcome,
    /// Set for generated tests (saved on pass).
    project: Option<SideProject>,
    plan: Option<(BackendKind, Vec<(BackendKind, String)>, Vec<String>)>,
}

async fn finish(store: &mut Store, router: &Router, req: &TestRequest, f: Finished) -> Result<TestReport> {
    // Visual check (Claude only; needs a key and screenshots).
    let mut visual = None;
    let mut visual_skipped = None;
    if !req.visual {
        visual_skipped = Some("disabled".to_string());
    } else if !router.has_claude() {
        visual_skipped = Some("no Claude API key".to_string());
    } else if f.outcome.screenshots.is_empty() {
        visual_skipped = Some("no screenshots".to_string());
    } else {
        match visual_check(store, router, &f).await {
            Ok(v) => visual = Some(v),
            Err(e) => visual_skipped = Some(format!("failed: {}", format!("{e:#}").lines().next().unwrap_or_default())),
        }
    }
    let passed = f.outcome.passed && visual.as_ref().is_none_or(|v| v.verdict != "fail");

    let mut saved_to = None;
    if let (true, Some(project)) = (passed, &f.project) {
        let target = match &req.save {
            SaveTo::Never => None,
            SaveTo::Path(p) => Some(p.clone()),
            SaveTo::Auto => Some(auto_save_path(&req.cwd, &project.name)?),
        };
        if let Some(path) = target {
            project.save(&path)?;
            saved_to = Some(path);
        }
    }

    // Learning: score the patterns used to write the test, record the episode, reflect.
    let (plan_backend, escalations, used) = match f.plan.clone() {
        Some((b, e, u)) => (Some(b), e, u),
        None => (None, Vec::new(), Vec::new()),
    };
    if passed {
        store.adjust_patterns(&used, learn::SUCCESS_BONUS, true)?;
    } else if f.outcome.first_failure().and_then(|s| s.error.as_deref()).is_some_and(is_authoring_error) {
        // Locator/timing failures point at the test, not the site.
        store.adjust_patterns(&used, -learn::FAILURE_PENALTY, true)?;
    }

    let task = req.task_id.as_deref().map(|t| store.task(t)).transpose()?;
    let summary = summarize(&f, passed, visual.as_ref());
    let episode_id = store.record_episode(&NewEpisode {
        kind: EpisodeKind::WebTest,
        goal_id: task.as_ref().map(|t| t.goal_id.clone()),
        task_id: task.as_ref().map(|t| t.id.clone()),
        outcome: if passed { EpisodeOutcome::Pass } else { EpisodeOutcome::Fail },
        summary,
        embed_text: format!("{} on {}", f.verify, host_of(&f.url)),
        details: json!({"run_id": f.run_id, "url": f.url}),
        duration_secs: Some(f.outcome.steps.iter().map(|s| s.ms as i64).sum::<i64>() / 1000),
        patterns_used: used.clone(),
    })?;
    let mut learning = learn::reflect_after(store, router, episode_id, req.reflect).await?;

    if let Some(t) = &task {
        let notes = match f.outcome.first_failure() {
            Some(s) if !passed => format!("web test {} failed at {}", f.run_id, describe_step(s)),
            _ if !passed => format!("web test {} failed the visual check", f.run_id),
            _ => format!("web test {} passed", f.run_id),
        };
        let outcome = if passed { Outcome::Pass } else { Outcome::Fail };
        let c = store.complete_task(&t.id, outcome, &notes)?;
        // The web-test episode above carries the detail; don't reflect twice.
        let task_report = learn::after_task_result(store, router, &c, &notes, false).await?;
        learning.reinforced.extend(task_report.reinforced);
        learning.penalized.extend(task_report.penalized);
    }

    let run = TestRun {
        id: f.run_id,
        url: f.url,
        verify: f.verify,
        name: f.name,
        status: if passed { "pass" } else { "fail" }.into(),
        side_path: saved_to.or(f.side_path),
        task_id: req.task_id.clone(),
        outcome: f.outcome,
        visual,
        episode_id,
        created_at: Utc::now(),
    };
    store.record_test_run(&run)?;
    Ok(TestReport { run, plan_backend, escalations, patterns_used: used, visual_skipped, learning })
}

fn is_authoring_error(e: &str) -> bool {
    ["not found", "timed out", "unsupported command", "invalid locator", "not interactable"]
        .iter()
        .any(|k| e.contains(k))
}

async fn visual_check(store: &mut Store, router: &Router, f: &Finished) -> Result<VisualVerdict> {
    // Final screenshot, plus the failure screenshot if there is one.
    let mut images = Vec::new();
    for p in f.outcome.screenshots.iter().rev().take(2) {
        images.push(std::fs::read(p)?);
    }
    let user = format!(
        "What should be true: {}\nURL: {}\nAutomated steps {}.\nThe screenshots are the final state{}.",
        f.verify,
        f.url,
        if f.outcome.passed { "all passed" } else { "failed" },
        if images.len() > 1 { " and the state at the first failure" } else { "" }
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "verdict": {"type": "string", "enum": ["pass", "fail", "unsure"]},
            "issues": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["verdict", "issues"],
        "additionalProperties": false
    });
    let req = JsonRequest {
        purpose: Purpose::VisualCheck,
        system: VISUAL_PROMPT.into(),
        user,
        schema,
        max_tokens: 2000,
        images,
    };
    Ok(router.run::<VisualVerdict>(store, &req, |_| Ok(())).await?.value)
}

fn summarize(f: &Finished, passed: bool, visual: Option<&VisualVerdict>) -> String {
    let mut s = format!(
        "Web test on {}\nURL: {}\nWhat was verified: {}\nResult: {}\nSteps:\n",
        host_of(&f.url),
        f.url,
        f.verify,
        if passed { "pass" } else { "fail" }
    );
    for st in f.outcome.steps.iter().take(40) {
        match &st.error {
            None if st.setup => s.push_str(&format!("  {}. {} ok (setup)\n", st.index + 1, describe_step(st))),
            None => s.push_str(&format!("  {}. {} ok\n", st.index + 1, describe_step(st))),
            Some(e) => s.push_str(&format!(
                "  {}. {} FAILED: {}\n",
                st.index + 1,
                describe_step(st),
                e.lines().next().unwrap_or(e)
            )),
        }
    }
    if !f.outcome.console_errors.is_empty() {
        s.push_str(&format!("Console errors: {}\n", f.outcome.console_errors.join(" | ")));
    }
    if !f.outcome.network_failures.is_empty() {
        s.push_str(&format!("Failed requests: {}\n", f.outcome.network_failures.join(" | ")));
    }
    if let Some(v) = visual {
        s.push_str(&format!("Visual check: {}", v.verdict));
        if !v.issues.is_empty() {
            s.push_str(&format!(" — {}", v.issues.join("; ")));
        }
        s.push('\n');
    }
    s
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let s: String = s.chars().take(50).collect();
    if s.is_empty() { "test".into() } else { s }
}

fn auto_save_path(cwd: &Path, name: &str) -> Result<PathBuf> {
    let dir = match crate::context::repo_root(cwd) {
        Some(root) => root.join("tests").join("commonshell"),
        None => config::data_dir()?.join("tests"),
    };
    let base = slug(name);
    let mut path = dir.join(format!("{base}.side"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base}-{n}.side"));
        n += 1;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(c: &str, t: &str) -> PlannedCommand {
        PlannedCommand { command: c.into(), target: t.into(), value: String::new() }
    }

    #[test]
    fn validates_generated_tests() {
        let ok = TestPlanOutput { name: "t".into(), commands: vec![cmd("open", "/"), cmd("assertText", "id=total")] };
        check_plan(&ok).unwrap();
        let no_open = TestPlanOutput { name: "t".into(), commands: vec![cmd("assertText", "id=total")] };
        assert!(check_plan(&no_open).is_err());
        let no_check = TestPlanOutput { name: "t".into(), commands: vec![cmd("open", "/"), cmd("click", "id=x")] };
        assert!(check_plan(&no_check).unwrap_err().to_string().contains("checks nothing"));
        let no_target = TestPlanOutput { name: "t".into(), commands: vec![cmd("open", "/"), cmd("assertText", " ")] };
        assert!(check_plan(&no_target).is_err());
    }

    #[test]
    fn hosts_and_slugs() {
        assert_eq!(host_of("https://Shop.Example.com:8443/cart?x=1"), "shop.example.com:8443");
        assert_eq!(slug("Cart total shows $19.99!"), "cart-total-shows-19-99");
        assert_eq!(slug("!!!"), "test");
    }
}
