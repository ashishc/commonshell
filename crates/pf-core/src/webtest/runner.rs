//! Runs Selenium IDE commands against a WebDriver session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::side::{SideCommand, SideTest};
use super::webdriver::{Element, Session, is_transient};

/// Commands this runner understands. Unknown commands fail their step.
pub const SUPPORTED: &[&str] = &[
    "open",
    "click",
    "clickAt",
    "doubleClick",
    "doubleClickAt",
    "type",
    "sendKeys",
    "select",
    "check",
    "uncheck",
    "submit",
    "pause",
    "setWindowSize",
    "mouseOver",
    "executeScript",
    "runScript",
    "store",
    "storeText",
    "storeValue",
    "storeTitle",
    "storeAttribute",
    "echo",
    "assert",
    "assertText",
    "verifyText",
    "assertNotText",
    "verifyNotText",
    "assertTitle",
    "verifyTitle",
    "assertElementPresent",
    "verifyElementPresent",
    "assertElementNotPresent",
    "verifyElementNotPresent",
    "assertValue",
    "verifyValue",
    "assertChecked",
    "verifyChecked",
    "assertNotChecked",
    "verifyNotChecked",
    "assertEditable",
    "verifyEditable",
    "waitForElementPresent",
    "waitForElementNotPresent",
    "waitForElementVisible",
    "waitForElementNotVisible",
    "waitForElementEditable",
    "waitForText",
    // Extensions for touch UIs (not in Selenium IDE): value = distance in px, default 150.
    "swipeRight",
    "swipeLeft",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub index: usize,
    pub command: String,
    pub target: String,
    pub value: String,
    pub ok: bool,
    pub error: Option<String>,
    pub ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunOutcome {
    pub steps: Vec<StepResult>,
    pub passed: bool,
    pub console_errors: Vec<String>,
    pub network_failures: Vec<String>,
    pub screenshots: Vec<PathBuf>,
    pub final_url: String,
    pub title: String,
    /// Output of `echo` commands.
    pub log: Vec<String>,
}

impl RunOutcome {
    pub fn first_failure(&self) -> Option<&StepResult> {
        self.steps.iter().find(|s| !s.ok)
    }
}

pub struct Runner<'a> {
    wd: &'a Session,
    /// Live watcher and this run's id (see `Live`).
    live: Option<(super::Live, String)>,
    last_frame: std::sync::Mutex<Option<Instant>>,
    base_url: String,
    /// Per-lookup implicit wait.
    timeout: Duration,
    shots: PathBuf,
    vars: HashMap<String, Value>,
    out: RunOutcome,
}

/// Map a Selenium IDE locator to a W3C strategy.
pub fn locator(target: &str) -> (&'static str, String) {
    let attr = |name: &str, v: &str| format!("[{name}=\"{}\"]", v.replace('\\', "\\\\").replace('"', "\\\""));
    let t = target.trim();
    if let Some((kind, v)) = t.split_once('=') {
        match kind {
            "css" => return ("css selector", v.to_string()),
            "xpath" => return ("xpath", v.to_string()),
            "id" => return ("css selector", attr("id", v)),
            "name" => return ("css selector", attr("name", v)),
            "linkText" | "link" => return ("link text", v.to_string()),
            "partialLinkText" => return ("partial link text", v.to_string()),
            "accessibility id" | "accessibilityId" => return ("accessibility id", v.to_string()),
            _ => {}
        }
    }
    if t.starts_with("//") || t.starts_with("(//") {
        ("xpath", t.to_string())
    } else if t.starts_with('#') || t.starts_with('.') || t.starts_with('[') {
        ("css selector", t.to_string())
    } else {
        ("css selector", attr("id", t))
    }
}

/// Replace `${KEY_*}` names with WebDriver key codes.
pub fn special_keys(s: &str) -> String {
    const KEYS: [(&str, char); 10] = [
        ("${KEY_ENTER}", '\u{E007}'),
        ("${KEY_TAB}", '\u{E004}'),
        ("${KEY_ESC}", '\u{E00C}'),
        ("${KEY_ESCAPE}", '\u{E00C}'),
        ("${KEY_BACKSPACE}", '\u{E003}'),
        ("${KEY_DELETE}", '\u{E017}'),
        ("${KEY_UP}", '\u{E013}'),
        ("${KEY_DOWN}", '\u{E015}'),
        ("${KEY_LEFT}", '\u{E012}'),
        ("${KEY_RIGHT}", '\u{E014}'),
    ];
    KEYS.iter().fold(s.to_string(), |acc, (name, c)| acc.replace(name, &c.to_string()))
}

/// Resolve an `open` target like Selenium IDE: absolute URLs as-is, `/path`
/// against the base URL's origin, anything else against the base URL.
pub fn resolve_url(base: &str, target: &str) -> String {
    if target.contains("://") || target.starts_with("about:") || target.starts_with("data:") {
        return target.to_string();
    }
    let base = base.trim_end_matches('/');
    if target.starts_with('/') {
        let after_scheme = base.find("://").map_or(0, |i| i + 3);
        let origin_end = base[after_scheme..].find('/').map_or(base.len(), |i| after_scheme + i);
        format!("{}{target}", &base[..origin_end])
    } else if target.is_empty() {
        base.to_string()
    } else {
        format!("{base}/{target}")
    }
}

/// Chrome logs failed loads as "<url> - Failed to load resource: the server
/// responded with a status of 503 (...)"; turn that into "503 <url>".
fn failed_resource(msg: &str) -> Option<String> {
    let (url, rest) = msg.split_once(" - Failed to load resource: ")?;
    let status = rest.split("status of ").nth(1)?.split_whitespace().next()?;
    Some(format!("{status} {}", url.trim()))
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Collects console errors and failed requests when the driver has no log endpoint.
const CAPTURE_SCRIPT: &str = "if (!window.__pf) { window.__pf = []; \
    window.addEventListener('error', e => window.__pf.push(String(e.message))); \
    const ce = console.error; console.error = (...a) => { window.__pf.push(a.map(String).join(' ')); ce.apply(console, a); }; }";

/// Resources (including fetch/XHR) that finished with an HTTP error status.
const NETWORK_SCRIPT: &str = "return performance.getEntriesByType('resource').concat(performance.getEntriesByType('navigation')) \
    .filter(e => e.responseStatus >= 400).map(e => e.responseStatus + ' ' + e.name);";

impl<'a> Runner<'a> {
    pub fn new(wd: &'a Session, base_url: &str, timeout: Duration, shots: &Path) -> Self {
        Self {
            wd,
            base_url: base_url.trim_end_matches('/').to_string(),
            timeout,
            shots: shots.to_path_buf(),
            vars: HashMap::new(),
            out: RunOutcome::default(),
            live: None,
            last_frame: std::sync::Mutex::new(None),
        }
    }

    /// Report progress to a watcher as the run goes.
    pub fn with_live(mut self, live: Option<super::Live>, run_id: &str) -> Self {
        self.live = live.map(|l| (l, run_id.to_string()));
        self
    }

    fn emit(&self, mut event: Value) {
        if let Some((live, run_id)) = &self.live {
            event["run_id"] = Value::String(run_id.clone());
            (live.0)(event);
        }
    }

    /// Send what the page looks like now, at most every `min_gap`.
    async fn frame(&self, min_gap: Duration) {
        if self.live.is_none() {
            return;
        }
        {
            let mut last = self.last_frame.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|t| t.elapsed() < min_gap) {
                return;
            }
            *last = Some(Instant::now());
        }
        if let Ok(png) = self.wd.screenshot().await {
            use base64::Engine;
            let url = self.wd.current_url().await.unwrap_or_default();
            self.emit(serde_json::json!({
                "type": "frame",
                "url": url,
                "png": base64::engine::general_purpose::STANDARD.encode(png),
            }));
        }
    }

    pub async fn run(mut self, test: &SideTest) -> Result<RunOutcome> {
        std::fs::create_dir_all(&self.shots)?;
        self.emit(serde_json::json!({
            "type": "run_start",
            "name": test.name,
            "base_url": self.base_url,
            "steps": test.commands.iter().enumerate()
                .filter(|(_, c)| !c.command.trim().is_empty() && !c.command.starts_with("//"))
                .map(|(i, c)| serde_json::json!({"index": i, "command": c.command, "target": c.target, "value": c.value}))
                .collect::<Vec<_>>(),
        }));
        let mut failed_hard = false;
        for (index, cmd) in test.commands.iter().enumerate() {
            if cmd.command.trim().is_empty() || cmd.command.starts_with("//") {
                continue;
            }
            self.emit(serde_json::json!({"type": "step", "index": index, "state": "running"}));
            let started = Instant::now();
            let result = self.step(cmd).await;
            let ms = started.elapsed().as_millis() as u64;
            let ok = result.is_ok();
            self.emit(serde_json::json!({
                "type": "step",
                "index": index,
                "state": if ok { "ok" } else { "fail" },
                "error": result.as_ref().err().map(|e| format!("{e:#}")),
                "ms": ms,
            }));
            self.frame(Duration::ZERO).await;
            self.out.steps.push(StepResult {
                index,
                command: cmd.command.clone(),
                target: cmd.target.clone(),
                value: cmd.value.clone(),
                ok,
                error: result.err().map(|e| format!("{e:#}")),
                ms,
            });
            if !ok {
                if self.out.steps.iter().filter(|s| !s.ok).count() == 1 {
                    self.shot(&format!("step-{index}-failed")).await;
                }
                // verify* failures are soft: record and continue.
                if !cmd.command.starts_with("verify") {
                    failed_hard = true;
                    break;
                }
            }
        }
        self.collect_diagnostics().await;
        self.shot("final").await;
        self.out.final_url = self.wd.current_url().await.unwrap_or_default();
        self.out.title = self.wd.title().await.unwrap_or_default();
        self.out.passed = !failed_hard && self.out.steps.iter().all(|s| s.ok);
        self.emit(serde_json::json!({
            "type": "run_end",
            "passed": self.out.passed,
            "final_url": self.out.final_url,
            "title": self.out.title,
        }));
        Ok(self.out)
    }

    async fn shot(&mut self, name: &str) {
        if let Ok(png) = self.wd.screenshot().await {
            let path = self.shots.join(format!("{name}.png"));
            if std::fs::write(&path, png).is_ok() {
                self.out.screenshots.push(path);
            }
        }
    }

    async fn collect_diagnostics(&mut self) {
        for entry in self.wd.browser_log().await {
            if entry["level"] == "SEVERE" {
                let msg = entry["message"].as_str().unwrap_or_default().to_string();
                // Browsers request /favicon.ico on their own; a missing one is noise.
                if msg.contains("/favicon.ico") {
                    continue;
                }
                if let Some(failure) = failed_resource(&msg) {
                    if !self.out.network_failures.contains(&failure) {
                        self.out.network_failures.push(failure);
                    }
                } else if !self.out.console_errors.contains(&msg) {
                    self.out.console_errors.push(msg);
                }
            }
        }
        if let Ok(Value::Array(errs)) = self.wd.execute("return window.__pf || [];", vec![]).await {
            for e in errs.iter().filter_map(Value::as_str) {
                if !self.out.console_errors.iter().any(|c| c.contains(e)) {
                    self.out.console_errors.push(e.to_string());
                }
            }
        }
        if let Ok(Value::Array(fails)) = self.wd.execute(NETWORK_SCRIPT, vec![]).await {
            for f in fails.iter().filter_map(Value::as_str) {
                if !self.out.network_failures.iter().any(|n| n == f) {
                    self.out.network_failures.push(f.to_string());
                }
            }
        }
    }

    fn subst(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (k, v) in &self.vars {
            let text = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            out = out.replace(&format!("${{{k}}}"), &text);
        }
        out
    }

    fn resolve_url(&self, target: &str) -> String {
        resolve_url(&self.base_url, target)
    }

    /// Find an element, trying the primary locator then recorded alternatives,
    /// retrying until the implicit wait runs out.
    async fn find(&self, cmd: &SideCommand, target: &str) -> Result<Element> {
        let mut locators = vec![target.to_string()];
        locators.extend(cmd.targets.iter().map(|(l, _)| self.subst(l)).filter(|l| l != target));
        let deadline = Instant::now() + self.timeout;
        loop {
            let mut last = None;
            for l in &locators {
                let (using, value) = locator(l);
                match self.wd.find(using, &value).await {
                    Ok(el) => return Ok(el),
                    Err(e) if is_transient(&e) => last = Some(e),
                    Err(e) => return Err(e).with_context(|| format!("invalid locator {l:?}")),
                }
            }
            if Instant::now() >= deadline {
                return Err(last.unwrap_or_else(|| anyhow!("not found")))
                    .with_context(|| format!("element {target:?} not found"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Find then act, retrying transient failures (overlays, re-renders) until the wait runs out.
    async fn with_element<T, F, Fut>(&self, cmd: &SideCommand, target: &str, act: F) -> Result<T>
    where
        F: Fn(Element) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let deadline = Instant::now() + self.timeout;
        loop {
            let el = self.find(cmd, target).await?;
            match act(el).await {
                Err(e) if is_transient(&e) && Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                other => return other,
            }
        }
    }

    /// Poll `check` until it returns true or `limit` passes.
    async fn wait_until<F, Fut>(&self, limit: Duration, what: &str, check: F) -> Result<()>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<bool>>,
    {
        let deadline = Instant::now() + limit;
        loop {
            match check().await {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(e) if is_transient(&e) => {}
                Err(e) => return Err(e),
            }
            if Instant::now() >= deadline {
                bail!("timed out after {} ms waiting for {what}", limit.as_millis());
            }
            // While waiting, let a watcher see the page change.
            self.frame(Duration::from_millis(700)).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Assertions retry until the implicit wait runs out, so content that is
    /// still loading doesn't fail a test that would pass a moment later.
    async fn eventually<F, Fut>(&self, check: F) -> Result<()>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        let deadline = Instant::now() + self.timeout;
        loop {
            match check().await {
                Ok(()) => return Ok(()),
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    fn wait_limit(&self, value: &str) -> Duration {
        value.trim().parse::<u64>().map(Duration::from_millis).unwrap_or(Duration::from_secs(15))
    }

    async fn exists(&self, target: &str) -> Result<bool> {
        let (using, value) = locator(target);
        Ok(!self.wd.find_all(using, &value).await?.is_empty())
    }

    async fn step(&mut self, cmd: &SideCommand) -> Result<()> {
        let target = self.subst(&cmd.target);
        let value = self.subst(&cmd.value);
        let wd = self.wd;
        let name = cmd.command.as_str();
        match name {
            "open" => {
                wd.goto(&self.resolve_url(&target)).await?;
                self.collect_diagnostics().await;
                wd.execute(CAPTURE_SCRIPT, vec![]).await?;
            }
            "click" | "clickAt" => self.with_element(cmd, &target, |el| async move { wd.click(&el).await }).await?,
            "doubleClick" | "doubleClickAt" => {
                self.with_element(cmd, &target, |el| async move { wd.pointer(&el, true).await }).await?
            }
            "mouseOver" => self.with_element(cmd, &target, |el| async move { wd.pointer(&el, false).await }).await?,
            "swipeRight" | "swipeLeft" => {
                let distance: i64 = value.trim().parse().unwrap_or(150);
                let dx = if name == "swipeRight" { distance } else { -distance };
                self.with_element(cmd, &target, |el| async move { wd.swipe(&el, dx).await }).await?
            }
            "type" => {
                let text = special_keys(&value);
                self.with_element(cmd, &target, |el| {
                    let text = text.clone();
                    async move {
                        wd.clear(&el).await?;
                        wd.send_keys(&el, &text).await
                    }
                })
                .await?
            }
            "sendKeys" => {
                let text = special_keys(&value);
                self.with_element(cmd, &target, |el| {
                    let text = text.clone();
                    async move { wd.send_keys(&el, &text).await }
                })
                .await?
            }
            "select" => {
                let (using, sel) = match value.split_once('=') {
                    Some(("label", l)) => {
                        ("xpath", format!(".//option[normalize-space(.)='{}']", l.replace('\'', "\\'")))
                    }
                    Some(("value", v)) => ("css selector", format!("option[value=\"{v}\"]")),
                    Some(("index", i)) => {
                        ("css selector", format!("option:nth-of-type({})", i.parse::<usize>().unwrap_or(0) + 1))
                    }
                    _ => ("xpath", format!(".//option[normalize-space(.)='{value}']")),
                };
                self.with_element(cmd, &target, |el| {
                    let sel = sel.clone();
                    async move {
                        let opt = wd.find_in(&el, using, &sel).await?;
                        wd.click(&opt).await
                    }
                })
                .await?
            }
            "check" | "uncheck" => {
                let want = name == "check";
                self.with_element(cmd, &target, |el| async move {
                    if wd.is_selected(&el).await? != want {
                        wd.click(&el).await?;
                    }
                    Ok(())
                })
                .await?
            }
            "submit" => {
                self.with_element(cmd, &target, |el| async move {
                    wd.execute("(arguments[0].form || arguments[0]).requestSubmit()", vec![Session::element_arg(&el)])
                        .await
                        .map(|_| ())
                })
                .await?
            }
            "pause" => tokio::time::sleep(Duration::from_millis(target.trim().parse().unwrap_or(1000))).await,
            "setWindowSize" => {
                let (w, h) = target.split_once('x').context("setWindowSize target must look like 1280x800")?;
                wd.set_window_size(w.trim().parse()?, h.trim().parse()?).await?;
            }
            "executeScript" | "runScript" => {
                let result = wd.execute(&target, vec![]).await?;
                if !value.is_empty() {
                    self.vars.insert(value, result);
                }
            }
            "store" => {
                self.vars.insert(value, Value::String(target));
            }
            "storeText" => {
                let t = self.with_element(cmd, &target, |el| async move { wd.text(&el).await }).await?;
                self.vars.insert(value, Value::String(t));
            }
            "storeValue" => {
                let v = self.with_element(cmd, &target, |el| async move { wd.property(&el, "value").await }).await?;
                self.vars.insert(value, v);
            }
            "storeAttribute" => {
                let (loc, attr) = target.rsplit_once('@').context("storeAttribute target must be locator@attribute")?;
                let attr = attr.to_string();
                let v = self
                    .with_element(cmd, loc, |el| {
                        let attr = attr.clone();
                        async move { wd.attribute(&el, &attr).await }
                    })
                    .await?;
                self.vars.insert(value, v.map(Value::String).unwrap_or(Value::Null));
            }
            "storeTitle" => {
                let t = wd.title().await?;
                self.vars.insert(value, Value::String(t));
            }
            "echo" => self.out.log.push(target),
            "assert" => {
                let actual = self.vars.get(&target).map(|v| match v {
                    Value::String(s) => s.clone(),
                    o => o.to_string(),
                });
                if actual.as_deref() != Some(value.as_str()) {
                    bail!("variable {target} is {actual:?}, expected {value:?}");
                }
            }
            "assertText" | "verifyText" | "assertNotText" | "verifyNotText" => {
                let expect_equal = !name.contains("Not");
                let want = normalize_ws(&value);
                self.eventually(|| async {
                    let actual =
                        normalize_ws(&self.with_element(cmd, &target, |el| async move { wd.text(&el).await }).await?);
                    if (actual == want) != expect_equal {
                        let rel = if expect_equal { "expected" } else { "expected anything but" };
                        bail!("text of {target} is {actual:?}, {rel} {value:?}");
                    }
                    Ok(())
                })
                .await?
            }
            "waitForText" => {
                let limit = Duration::from_secs(15);
                let want = normalize_ws(&value);
                self.wait_until(limit, &format!("{target} to have text {value:?}"), || {
                    let (target, want) = (target.clone(), want.clone());
                    async move {
                        let (using, v) = locator(&target);
                        let el = wd.find(using, &v).await?;
                        Ok(normalize_ws(&wd.text(&el).await?) == want)
                    }
                })
                .await?
            }
            "assertTitle" | "verifyTitle" => {
                self.eventually(|| async {
                    let t = wd.title().await?;
                    if normalize_ws(&t) != normalize_ws(&target) {
                        bail!("title is {t:?}, expected {target:?}");
                    }
                    Ok(())
                })
                .await?
            }
            "assertElementPresent" | "verifyElementPresent" => {
                self.find(cmd, &target).await?;
            }
            "assertElementNotPresent" | "verifyElementNotPresent" => {
                self.eventually(|| async {
                    if self.exists(&target).await? {
                        bail!("element {target:?} is present");
                    }
                    Ok(())
                })
                .await?
            }
            "assertValue" | "verifyValue" => {
                self.eventually(|| async {
                    let v =
                        self.with_element(cmd, &target, |el| async move { wd.property(&el, "value").await }).await?;
                    let actual = v.as_str().unwrap_or_default().to_string();
                    if actual != value {
                        bail!("value of {target} is {actual:?}, expected {value:?}");
                    }
                    Ok(())
                })
                .await?
            }
            "assertChecked" | "verifyChecked" | "assertNotChecked" | "verifyNotChecked" => {
                let want = !name.contains("Not");
                self.eventually(|| async {
                    let got = self.with_element(cmd, &target, |el| async move { wd.is_selected(&el).await }).await?;
                    if got != want {
                        bail!("{target} is {}checked", if got { "" } else { "not " });
                    }
                    Ok(())
                })
                .await?
            }
            "assertEditable" | "verifyEditable" => {
                let editable = self
                    .with_element(cmd, &target, |el| async move {
                        Ok(wd.is_enabled(&el).await? && wd.attribute(&el, "readonly").await?.is_none())
                    })
                    .await?;
                if !editable {
                    bail!("{target} is not editable");
                }
            }
            "waitForElementPresent" => {
                let limit = self.wait_limit(&value);
                self.wait_until(limit, &format!("{target} to be present"), || self.exists(&target)).await?
            }
            "waitForElementNotPresent" => {
                let limit = self.wait_limit(&value);
                self.wait_until(limit, &format!("{target} to disappear"), || async { Ok(!self.exists(&target).await?) })
                    .await?
            }
            "waitForElementVisible" | "waitForElementNotVisible" | "waitForElementEditable" => {
                let limit = self.wait_limit(&value);
                let what = format!("{target} to be {}", &name[14..].to_lowercase());
                self.wait_until(limit, &what, || {
                    let target = target.clone();
                    async move {
                        let (using, v) = locator(&target);
                        let found = wd.find_all(using, &v).await?;
                        let Some(el) = found.first() else {
                            return Ok(name == "waitForElementNotVisible");
                        };
                        Ok(match name {
                            "waitForElementVisible" => wd.is_displayed(el).await?,
                            "waitForElementNotVisible" => !wd.is_displayed(el).await?,
                            _ => wd.is_enabled(el).await? && wd.attribute(el, "readonly").await?.is_none(),
                        })
                    }
                })
                .await?
            }
            other => bail!("unsupported command {other:?} (supported: {})", SUPPORTED.join(", ")),
        }
        Ok(())
    }
}

/// Short human-readable description of a step, for summaries.
pub fn describe_step(s: &StepResult) -> String {
    let mut d = s.command.clone();
    if !s.target.is_empty() {
        d.push_str(&format!(" {}", s.target));
    }
    if !s.value.is_empty() {
        d.push_str(&format!(" {:?}", s.value));
    }
    d
}

pub fn to_json(o: &RunOutcome) -> Value {
    json!(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_locators() {
        assert_eq!(locator("css=#a > b"), ("css selector", "#a > b".into()));
        assert_eq!(locator("xpath=//div[@id='x']"), ("xpath", "//div[@id='x']".into()));
        assert_eq!(locator("id=total"), ("css selector", "[id=\"total\"]".into()));
        assert_eq!(locator("name=q\"x"), ("css selector", "[name=\"q\\\"x\"]".into()));
        assert_eq!(locator("linkText=Sign in"), ("link text", "Sign in".into()));
        assert_eq!(locator("//button"), ("xpath", "//button".into()));
        assert_eq!(locator("#cart"), ("css selector", "#cart".into()));
        assert_eq!(locator("checkout"), ("css selector", "[id=\"checkout\"]".into()));
        assert_eq!(locator("accessibility id=Login"), ("accessibility id", "Login".into()));
        // An "=" inside a CSS attribute selector is not a prefix.
        assert_eq!(locator("css=a[href='/x']"), ("css selector", "a[href='/x']".into()));
    }

    #[test]
    fn resolves_urls_like_selenium_ide() {
        assert_eq!(resolve_url("http://h:1/shop", "/cart"), "http://h:1/cart");
        assert_eq!(resolve_url("http://h:1/shop/", "cart"), "http://h:1/shop/cart");
        assert_eq!(resolve_url("http://h:1", "/"), "http://h:1/");
        assert_eq!(resolve_url("http://h:1/shop", ""), "http://h:1/shop");
        assert_eq!(resolve_url("http://h:1/shop", "https://x.test/a"), "https://x.test/a");
    }

    #[test]
    fn parses_failed_resource_logs() {
        let m =
            "http://h/api/x - Failed to load resource: the server responded with a status of 503 (Service Unavailable)";
        assert_eq!(failed_resource(m).as_deref(), Some("503 http://h/api/x"));
        assert_eq!(failed_resource("Uncaught TypeError: x"), None);
    }

    #[test]
    fn substitutes_keys() {
        assert_eq!(special_keys("hi${KEY_ENTER}"), "hi\u{E007}");
    }
}
