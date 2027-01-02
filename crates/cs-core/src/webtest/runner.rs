//! Commonshell's own Selenium IDE executor: runs the commands of a .side
//! test against any W3C WebDriver session (chromedriver, safaridriver,
//! Selenium Grid, Appium), one step at a time, with a clear error per step.
//!
//! The same commands run in a desktop or mobile web page and, through Appium,
//! in a native app (`Mode::Native`), where a few page-only commands don't
//! apply and locators mean native ones (see `locator_in`).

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
    "assertNotEditable",
    "verifyNotEditable",
    "assertSelectedValue",
    "verifySelectedValue",
    "assertNotSelectedValue",
    "verifyNotSelectedValue",
    "assertSelectedLabel",
    "verifySelectedLabel",
    "verify",
    "storeXpathCount",
    "executeAsyncScript",
    "waitForElementPresent",
    "waitForElementNotPresent",
    "waitForElementVisible",
    "waitForElementNotVisible",
    "waitForElementEditable",
    "waitForElementNotEditable",
    "waitForText",
    // Extensions for touch UIs and phones (not in Selenium IDE).
    // swipe*/scroll*: target = element to start on (empty: the screen's
    // middle); value = distance in px or "N%" of the screen (default 150 px
    // on an element, half the screen otherwise). The finger moves in the
    // swipe direction; scrollDown moves it up, so content below comes into view.
    "tap",
    "swipeRight",
    "swipeLeft",
    "swipeUp",
    "swipeDown",
    "scrollDown",
    "scrollUp",
    "back",
    "hideKeyboard",
];

/// Commands that need a web page (DOM, JavaScript, a browser window), so
/// they don't apply in a native app.
pub const WEB_ONLY: &[&str] = &[
    "submit",
    "select",
    "setWindowSize",
    "mouseOver",
    "runScript",
    "executeAsyncScript",
    "storeTitle",
    "assertTitle",
    "verifyTitle",
    "assertSelectedValue",
    "verifySelectedValue",
    "assertNotSelectedValue",
    "verifyNotSelectedValue",
    "assertSelectedLabel",
    "verifySelectedLabel",
];

/// What the session is driving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// A web page: desktop browsers, and mobile browsers through Appium.
    #[default]
    Web,
    /// A native app through Appium (UiAutomator2 or XCUITest).
    Native,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub index: usize,
    pub command: String,
    pub target: String,
    pub value: String,
    pub ok: bool,
    pub error: Option<String>,
    pub ms: u64,
    /// Run only to reach the selected steps (`--steps` on a fresh browser).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub setup: bool,
}

/// Which steps of a test to run (`cs test --side f --steps 3`), numbered as the
/// runner prints them: step N is the test's Nth command, comments included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    /// Inclusive ranges; `None` is "to the end".
    ranges: Vec<(usize, Option<usize>)>,
}

impl Steps {
    /// `3`, `2-5`, `4-` or a comma list of those.
    pub fn parse(s: &str) -> Result<Self> {
        let num = |t: &str| -> Result<usize> {
            match t.trim().parse::<usize>() {
                Ok(n) if n >= 1 => Ok(n),
                _ => anyhow::bail!("{t:?} is not a step number (steps start at 1)"),
            }
        };
        let mut ranges = vec![];
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let range = match part.split_once('-') {
                None => (num(part)?, Some(num(part)?)),
                Some((a, b)) if b.trim().is_empty() => (num(a)?, None),
                Some((a, b)) => {
                    let (a, b) = (num(a)?, num(b)?);
                    if b < a {
                        anyhow::bail!("step range {part:?} runs backwards");
                    }
                    (a, Some(b))
                }
            };
            ranges.push(range);
        }
        if ranges.is_empty() {
            anyhow::bail!("no steps given (use e.g. 3, 2-5 or 4-)");
        }
        Ok(Self { ranges })
    }

    /// Is step `n` (1-based) selected?
    pub fn contains(&self, n: usize) -> bool {
        self.ranges.iter().any(|&(a, b)| n >= a && b.is_none_or(|b| n <= b))
    }

    /// The first selected step.
    pub fn first(&self) -> usize {
        self.ranges.iter().map(|r| r.0).min().unwrap_or(1)
    }
}

impl std::fmt::Display for Steps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parts: Vec<String> = self
            .ranges
            .iter()
            .map(|&(a, b)| match b {
                Some(b) if b == a => a.to_string(),
                Some(b) => format!("{a}-{b}"),
                None => format!("{a}-"),
            })
            .collect();
        f.write_str(&parts.join(","))
    }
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
    context: Mode,
    /// Only these steps, and whether to run the ones before them first.
    steps: Option<(Steps, bool)>,
}

/// Map a Selenium IDE locator to a W3C strategy, in a web page.
pub fn locator(target: &str) -> (&'static str, String) {
    locator_in(target, Mode::Web)
}

/// Map a locator to a W3C (or Appium) strategy. Appium's own strategies work
/// with their names as prefixes: `accessibility id=`, `-android uiautomator=`,
/// `-ios predicate string=`, `-ios class chain=`, or the shorter
/// `accessibilityId=`, `uiautomator=`, `predicate=`, `classChain=`.
/// In a native app `id=` is the native id (Android resource-id, iOS name),
/// `name=` the element's name, `class=` its class, and a bare word an
/// accessibility id; in a page they're CSS as in Selenium IDE.
pub fn locator_in(target: &str, ctx: Mode) -> (&'static str, String) {
    let attr = |name: &str, v: &str| format!("[{name}=\"{}\"]", v.replace('\\', "\\\\").replace('"', "\\\""));
    let native = ctx == Mode::Native;
    let t = target.trim();
    if let Some((kind, v)) = t.split_once('=') {
        let v = v.to_string();
        match kind {
            "css" => return ("css selector", v),
            "xpath" => return ("xpath", v),
            "id" if native => return ("id", v),
            "id" => return ("css selector", attr("id", &v)),
            "name" if native => return ("name", v),
            "name" => return ("css selector", attr("name", &v)),
            "class" | "className" if native => return ("class name", v),
            "linkText" | "link" => return ("link text", v),
            "partialLinkText" => return ("partial link text", v),
            "accessibility id" | "accessibilityId" => return ("accessibility id", v),
            "-android uiautomator" | "uiautomator" => return ("-android uiautomator", v),
            "-ios predicate string" | "predicate" => return ("-ios predicate string", v),
            "-ios class chain" | "classChain" => return ("-ios class chain", v),
            _ => {}
        }
    }
    if t.starts_with("//") || t.starts_with("(//") {
        ("xpath", t.to_string())
    } else if native {
        ("accessibility id", t.to_string())
    } else if t.starts_with('#') || t.starts_with('.') || t.starts_with('[') {
        ("css selector", t.to_string())
    } else {
        ("css selector", attr("id", t))
    }
}

/// Split `mobile: swipeGesture {"direction": "up"}` (an Appium extension
/// command run through executeScript) into the script and its arguments.
pub fn script_args(target: &str) -> Result<(String, Vec<Value>)> {
    let t = target.trim();
    if !t.starts_with("mobile:") {
        return Ok((target.to_string(), vec![]));
    }
    match t.find('{') {
        Some(i) => {
            let args: Value = serde_json::from_str(&t[i..])
                .with_context(|| format!("the arguments of {:?} must be a JSON object", t[..i].trim()))?;
            Ok((t[..i].trim().to_string(), vec![args]))
        }
        None => Ok((t.to_string(), vec![])),
    }
}

/// A swipe distance: `"200"` px, `"40%"` of the screen, or the default.
fn distance(value: &str, span: Option<i64>, default: i64) -> Result<i64> {
    let v = value.trim();
    if v.is_empty() {
        return Ok(default);
    }
    if let Some(pct) = v.strip_suffix('%') {
        let pct: f64 = pct.trim().parse().with_context(|| format!("bad distance {value:?}"))?;
        let span = span.context("a % distance needs the screen size")?;
        return Ok((span as f64 * pct / 100.0).round() as i64);
    }
    v.parse().with_context(|| format!("distance must be pixels or N%, got {value:?}"))
}

/// The finger's direction for a swipe or scroll command.
fn finger_direction(command: &str) -> Option<(i64, i64)> {
    Some(match command {
        "swipeRight" => (1, 0),
        "swipeLeft" => (-1, 0),
        "swipeUp" | "scrollDown" => (0, -1),
        "swipeDown" | "scrollUp" => (0, 1),
        _ => return None,
    })
}

/// Replace `${KEY_*}` names with WebDriver key codes.
pub fn special_keys(s: &str) -> String {
    const KEYS: [(&str, char); 16] = [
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
        ("${KEY_HOME}", '\u{E011}'),
        ("${KEY_END}", '\u{E010}'),
        ("${KEY_PAGE_UP}", '\u{E00E}'),
        ("${KEY_PGUP}", '\u{E00E}'),
        ("${KEY_PAGE_DOWN}", '\u{E00F}'),
        ("${KEY_PGDN}", '\u{E00F}'),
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
const CAPTURE_SCRIPT: &str = "if (!window.__cs) { window.__cs = []; \
    window.addEventListener('error', e => window.__cs.push(String(e.message))); \
    const ce = console.error; console.error = (...a) => { window.__cs.push(a.map(String).join(' ')); ce.apply(console, a); }; }";

/// Resources (including fetch/XHR) that finished with an HTTP error status.
const NETWORK_SCRIPT: &str = "return performance.getEntriesByType('resource').concat(performance.getEntriesByType('navigation')) \
    .filter(e => e.responseStatus >= 400).map(e => e.responseStatus + ' ' + e.name);";

/// Clear an editable web `<input>` or `<textarea>` through its prototype `value`
/// setter and dispatch `input` + `change` so controlled frameworks (React's
/// `_valueTracker`) see the empty value. W3C WebDriver's `/element/{id}/clear`
/// assigns `el.value = ""` directly, updating React's tracker before events fire
/// so `onChange` is skipped and any re-render before `send_keys` restores the
/// old value. Returns `false` for other elements (contenteditable, file,
/// non-text, disabled, hidden) so the caller falls back to W3C `clear`.
const CLEAR_WEB_SCRIPT: &str = "const el = arguments[0]; \
    const win = el.ownerDocument && el.ownerDocument.defaultView; \
    const nonText = /^(button|checkbox|color|file|hidden|image|radio|range|reset|submit)$/i; \
    const proto = win && el instanceof win.HTMLTextAreaElement ? win.HTMLTextAreaElement.prototype \
        : win && el instanceof win.HTMLInputElement && !nonText.test(el.type) ? win.HTMLInputElement.prototype : null; \
    if (!proto || el.disabled || el.readOnly || (el.validity && el.validity.badInput)) return false; \
    if (!el.getClientRects().length || (typeof el.checkVisibility === 'function' && !el.checkVisibility({ visibilityProperty: true }))) return false; \
    if (el.value === '') return true; \
    el.focus(); \
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, ''); \
    el.dispatchEvent(new Event('input', { bubbles: true })); \
    el.dispatchEvent(new Event('change', { bubbles: true })); \
    return true;";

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
            context: Mode::Web,
            steps: None,
        }
    }

    /// Run only `steps`. With `setup`, the steps before the first selected one
    /// run first (a fresh browser); without it the selected steps start from
    /// wherever the page is (the microbrowser or your own tab).
    pub fn with_steps(mut self, steps: Option<Steps>, setup: bool) -> Self {
        self.steps = steps.map(|s| (s, setup));
        self
    }

    /// Start with these stored variables (`store`, `storeText`, ...).
    pub fn with_vars(mut self, vars: HashMap<String, Value>) -> Self {
        self.vars = vars;
        self
    }

    /// The stored variables now.
    pub fn vars(&self) -> &HashMap<String, Value> {
        &self.vars
    }

    /// Console errors and failed requests seen on the page so far.
    pub async fn diagnostics(&mut self) -> (Vec<String>, Vec<String>) {
        self.collect_diagnostics().await;
        (self.out.console_errors.clone(), self.out.network_failures.clone())
    }

    /// Run one command on the page as it is, outside a test.
    pub async fn exec(&mut self, cmd: &SideCommand) -> StepResult {
        let started = Instant::now();
        let result = self.step(cmd).await;
        StepResult {
            index: 0,
            command: cmd.command.clone(),
            target: cmd.target.clone(),
            value: cmd.value.clone(),
            ok: result.is_ok(),
            error: result.err().map(|e| format!("{e:#}")),
            ms: started.elapsed().as_millis() as u64,
            setup: false,
        }
    }

    /// Run step `index` (0-based)? `Some(true)` as setup, `Some(false)` as selected.
    fn plan(&self, index: usize) -> Option<bool> {
        match &self.steps {
            None => Some(false),
            Some((s, _)) if s.contains(index + 1) => Some(false),
            Some((s, true)) if index + 1 < s.first() => Some(true),
            Some(_) => None,
        }
    }

    /// Drive a native app (Appium) rather than a web page.
    pub fn in_context(mut self, context: Mode) -> Self {
        self.context = context;
        self
    }

    fn native(&self) -> bool {
        self.context == Mode::Native
    }

    /// Report progress to a watcher as the run goes.
    pub fn with_live(mut self, live: Option<super::Live>, run_id: &str) -> Self {
        self.live = live.map(|l| (l, run_id.to_string()));
        self
    }

    fn emit(&self, mut event: Value) {
        self.wd.progress(&event);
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
        let runnable = |c: &super::side::SideCommand| !c.command.trim().is_empty() && !c.command.starts_with("//");
        if let Some((steps, _)) = &self.steps {
            let any = test.commands.iter().enumerate().any(|(i, c)| runnable(c) && steps.contains(i + 1));
            if !any {
                let n = test.commands.len();
                anyhow::bail!("test {:?} has no step {steps} to run (it has steps 1-{n}; comments and blank commands don't run)", test.name);
            }
        }
        std::fs::create_dir_all(&self.shots)?;
        self.emit(serde_json::json!({
            "type": "run_start",
            "name": test.name,
            "base_url": self.base_url,
            "steps": test.commands.iter().enumerate()
                .filter(|(i, c)| runnable(c) && self.plan(*i).is_some())
                .map(|(i, c)| serde_json::json!({"index": i, "command": c.command, "target": c.target, "value": c.value}))
                .collect::<Vec<_>>(),
        }));
        let mut failed_hard = false;
        for (index, cmd) in test.commands.iter().enumerate() {
            if cmd.command.trim().is_empty() || cmd.command.starts_with("//") {
                continue;
            }
            let Some(setup) = self.plan(index) else { continue };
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
                error: result.err().map(|e| {
                    if setup { format!("setup step failed, so the selected steps didn't run: {e:#}") } else { format!("{e:#}") }
                }),
                ms,
                setup,
            });
            if !ok {
                if self.out.steps.iter().filter(|s| !s.ok).count() == 1 {
                    self.shot(&format!("step-{index}-failed")).await;
                }
                // verify* failures are soft: record and continue. A run the
                // browser ended (--target remote: tab closed, stopped) is over.
                if !cmd.command.starts_with("verify") || self.wd.ended().is_some() {
                    failed_hard = true;
                    break;
                }
            }
        }
        self.shot("final").await;
        // A native app has no console, URL or title.
        if !self.native() {
            self.collect_diagnostics().await;
            self.out.final_url = self.wd.current_url().await.unwrap_or_default();
            self.out.title = self.wd.title().await.unwrap_or_default();
        }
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
        if let Ok(Value::Array(errs)) = self.wd.execute("return window.__cs || [];", vec![]).await {
            for e in errs.iter().filter_map(Value::as_str) {
                if !self.out.console_errors.iter().any(|c| c.contains(e)) {
                    self.out.console_errors.push(e.to_string());
                }
            }
        }
        if let Ok(Value::Array(fails)) = self.wd.execute(NETWORK_SCRIPT, vec![]).await {
            for f in fails.iter().filter_map(Value::as_str) {
                // As above: the browser's own favicon request is noise.
                if f.ends_with("/favicon.ico") {
                    continue;
                }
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
                let (using, value) = locator_in(l, self.context);
                match self.wd.find(using, &value).await {
                    Ok(el) => return Ok(el),
                    Err(e) if is_transient(&e) => last = Some(e),
                    Err(e) if self.wd.ended().is_some() => return Err(e),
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
                Err(e) if Instant::now() >= deadline || self.wd.ended().is_some() => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    fn wait_limit(&self, value: &str) -> Duration {
        value.trim().parse::<u64>().map(Duration::from_millis).unwrap_or(Duration::from_secs(15))
    }

    async fn exists(&self, target: &str) -> Result<bool> {
        let (using, value) = locator_in(target, self.context);
        Ok(!self.wd.find_all(using, &value).await?.is_empty())
    }

    /// Checkbox or switch state: `selected` in a page; in a native app
    /// Android's `checked` attribute or an iOS switch's value.
    async fn is_checked(wd: &Session, native: bool, el: &Element) -> Result<bool> {
        if native {
            let el = &Self::toggle_of(wd, el).await;
            for attr in ["checked", "value"] {
                if let Ok(Some(v)) = wd.attribute(el, attr).await
                    && matches!(v.as_str(), "true" | "false" | "1" | "0")
                {
                    return Ok(v == "true" || v == "1");
                }
            }
            return wd.is_selected(el).await;
        }
        wd.is_selected(el).await
    }

    /// The switch itself for a native element. On iOS a settings row is a cell
    /// with the same id as a row-wide switch, which wraps the small switch that
    /// actually flips (tapping the row's middle does nothing), so go down to the
    /// innermost switch. Elsewhere `el` is used as it is.
    async fn toggle_of(wd: &Session, el: &Element) -> Element {
        if !wd.ios {
            return el.clone();
        }
        // A "class name" search matches the element itself, so ask for a switch
        // inside a switch (from the row), then any switch below (from the outer one).
        for chain in ["**/XCUIElementTypeSwitch/XCUIElementTypeSwitch", "**/XCUIElementTypeSwitch"] {
            if let Ok(inner) = wd.find_in(el, "-ios class chain", chain).await {
                return inner;
            }
        }
        el.clone()
    }

    /// A field's value: the `value` property in a page, the text (Android)
    /// or `value` attribute (iOS) in a native app.
    async fn value_of(wd: &Session, native: bool, el: &Element) -> Result<String> {
        if native {
            if let Ok(Some(v)) = wd.attribute(el, "value").await {
                return Ok(v);
            }
            return wd.text(el).await;
        }
        let v = wd.property(el, "value").await?;
        Ok(match v {
            Value::String(s) => s,
            Value::Null => String::new(),
            o => o.to_string(),
        })
    }

    async fn is_editable(wd: &Session, native: bool, el: &Element) -> Result<bool> {
        let enabled = wd.is_enabled(el).await?;
        // Native elements have no readonly attribute; enabled is all there is.
        Ok(enabled && (native || wd.attribute(el, "readonly").await?.is_none()))
    }

    async fn clear_web(wd: &Session, el: &Element) -> Result<bool> {
        let cleared = wd.execute(CLEAR_WEB_SCRIPT, vec![Session::element_arg(el)]).await?;
        Ok(cleared.as_bool().unwrap_or(false))
    }

    /// The screen (native) or viewport (page) size, for swipes.
    async fn viewport(&self) -> Result<(i64, i64)> {
        if self.native() {
            return self.wd.window_size().await;
        }
        let v = self.wd.execute("return [window.innerWidth, window.innerHeight];", vec![]).await?;
        let n = |i: usize| v[i].as_i64().context("could not read the viewport size");
        Ok((n(0)?, n(1)?))
    }

    async fn swipe(&self, cmd: &SideCommand, target: &str, value: &str, (fx, fy): (i64, i64)) -> Result<()> {
        let wd = self.wd;
        if target.trim().is_empty() {
            let (w, h) = self.viewport().await?;
            let span = if fx != 0 { w } else { h };
            let d = distance(value, Some(span), span / 2)?;
            // Centered on the middle of the screen.
            let (x, y) = (w / 2 - fx * d / 2, h / 2 - fy * d / 2);
            if wd.ios && !self.native() {
                // In iOS Safari a W3C touch action takes ~30 s; XCUITest's own drag
                // takes ~3. With a device-width viewport, CSS px are screen points
                // (give or take Safari's top bar, which doesn't matter mid-screen).
                let drag = json!({"duration": 0.3, "fromX": x, "fromY": y, "toX": x + fx * d, "toY": y + fy * d});
                if wd.execute("mobile: dragFromToForDuration", vec![drag]).await.is_ok() {
                    return Ok(());
                }
            }
            return wd.drag(json!("viewport"), x, y, fx * d, fy * d).await;
        }
        let span = if value.trim().ends_with('%') {
            let (w, h) = self.viewport().await?;
            Some(if fx != 0 { w } else { h })
        } else {
            None
        };
        let d = distance(value, span, 150)?;
        self.with_element(cmd, target, |el| async move {
            wd.drag(Session::element_arg(&el), 0, 0, fx * d, fy * d).await
        })
        .await
    }

    async fn step(&mut self, cmd: &SideCommand) -> Result<()> {
        let target = self.subst(&cmd.target);
        let value = self.subst(&cmd.value);
        let wd = self.wd;
        let name = cmd.command.as_str();
        let ctx = self.context;
        let native = self.native();
        if self.native() && WEB_ONLY.contains(&name) {
            bail!("{name} needs a web page and doesn't work in a native app");
        }
        match name {
            "open" if self.native() => {
                // In an app, `open` follows a deep link (myapp://cart); empty does nothing.
                if !target.trim().is_empty() {
                    wd.goto(&target).await?;
                }
            }
            "open" => {
                wd.goto(&self.resolve_url(&target)).await?;
                self.collect_diagnostics().await;
                wd.execute(CAPTURE_SCRIPT, vec![]).await?;
            }
            "click" | "clickAt" | "tap" => {
                self.with_element(cmd, &target, |el| async move { wd.click(&el).await }).await?
            }
            "doubleClick" | "doubleClickAt" => {
                self.with_element(cmd, &target, |el| async move { wd.pointer(&el, true).await }).await?
            }
            "mouseOver" => self.with_element(cmd, &target, |el| async move { wd.pointer(&el, false).await }).await?,
            "swipeRight" | "swipeLeft" | "swipeUp" | "swipeDown" | "scrollDown" | "scrollUp" => {
                let dir = finger_direction(name).context("no direction")?;
                self.swipe(cmd, &target, &value, dir).await?
            }
            "back" => wd.back().await?,
            "hideKeyboard" => wd.hide_keyboard().await?,
            "type" => {
                let text = special_keys(&value);
                self.with_element(cmd, &target, |el| {
                    let text = text.clone();
                    async move {
                        if native || !Self::clear_web(wd, &el).await? {
                            wd.clear(&el).await?;
                        }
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
                    if Self::is_checked(wd, native, &el).await? != want {
                        let el = if native { Self::toggle_of(wd, &el).await } else { el };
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
            "pause" => {
                let until = Instant::now() + Duration::from_millis(target.trim().parse().unwrap_or(1000));
                // Wake early if the browser ends the run (--target remote).
                while Instant::now() < until && self.wd.ended().is_none() {
                    tokio::time::sleep(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(100))).await;
                }
                if let Some(why) = self.wd.ended() {
                    return Err(super::remote::Detached(why).into());
                }
            }
            "setWindowSize" => {
                let (w, h) = target.split_once('x').context("setWindowSize target must look like 1280x800")?;
                wd.set_window_size(w.trim().parse()?, h.trim().parse()?).await?;
            }
            "executeScript" | "runScript" => {
                if self.native() && !target.trim().starts_with("mobile:") {
                    bail!("{name} needs a web page; in a native app only Appium's `mobile: ...` commands run");
                }
                let (script, args) = script_args(&target)?;
                let result = wd.execute(&script, args).await?;
                if !value.is_empty() {
                    self.vars.insert(value, result);
                }
            }
            "executeAsyncScript" => {
                let result = wd.execute_async(&target, vec![]).await?;
                if !value.is_empty() {
                    self.vars.insert(value, result);
                }
            }
            "storeXpathCount" => {
                let n = wd.find_all("xpath", target.strip_prefix("xpath=").unwrap_or(&target)).await?.len();
                self.vars.insert(value, json!(n));
            }
            "store" => {
                self.vars.insert(value, Value::String(target));
            }
            "storeText" => {
                let t = self.with_element(cmd, &target, |el| async move { wd.text(&el).await }).await?;
                self.vars.insert(value, Value::String(t));
            }
            "storeValue" => {
                let v =
                    self.with_element(cmd, &target, |el| async move { Self::value_of(wd, native, &el).await }).await?;
                self.vars.insert(value, Value::String(v));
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
            "assert" | "verify" => {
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
                        let (using, v) = locator_in(&target, ctx);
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
                    let actual = self
                        .with_element(cmd, &target, |el| async move { Self::value_of(wd, native, &el).await })
                        .await?;
                    if actual != value {
                        bail!("value of {target} is {actual:?}, expected {value:?}");
                    }
                    Ok(())
                })
                .await?
            }
            "assertSelectedValue" | "verifySelectedValue" | "assertNotSelectedValue" | "verifyNotSelectedValue"
            | "assertSelectedLabel" | "verifySelectedLabel" => {
                let expect_equal = !name.contains("Not");
                let what = if name.ends_with("Label") { "label" } else { "value" };
                // The chosen <option>'s value or visible text.
                let script = if what == "label" {
                    "const o = arguments[0].selectedOptions[0]; return o ? o.text : null;"
                } else {
                    "return arguments[0].value;"
                };
                self.eventually(|| async {
                    let got = self
                        .with_element(cmd, &target, |el| async move {
                            wd.execute(script, vec![Session::element_arg(&el)]).await
                        })
                        .await?;
                    let actual = got.as_str().map(normalize_ws);
                    if (actual.as_deref() == Some(normalize_ws(&value).as_str())) != expect_equal {
                        let rel = if expect_equal { "expected" } else { "expected anything but" };
                        bail!("selected {what} of {target} is {actual:?}, {rel} {value:?}");
                    }
                    Ok(())
                })
                .await?
            }
            "assertChecked" | "verifyChecked" | "assertNotChecked" | "verifyNotChecked" => {
                let want = !name.contains("Not");
                self.eventually(|| async {
                    let got = self
                        .with_element(cmd, &target, |el| async move { Self::is_checked(wd, native, &el).await })
                        .await?;
                    if got != want {
                        bail!("{target} is {}checked", if got { "" } else { "not " });
                    }
                    Ok(())
                })
                .await?
            }
            "assertEditable" | "verifyEditable" | "assertNotEditable" | "verifyNotEditable" => {
                let want = !name.contains("Not");
                let editable = self
                    .with_element(cmd, &target, |el| async move { Self::is_editable(wd, native, &el).await })
                    .await?;
                if editable != want {
                    bail!("{target} is {}editable", if editable { "" } else { "not " });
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
            "waitForElementVisible" | "waitForElementNotVisible" | "waitForElementEditable"
            | "waitForElementNotEditable" => {
                let limit = self.wait_limit(&value);
                let state = match name {
                    "waitForElementVisible" => "visible",
                    "waitForElementNotVisible" => "hidden",
                    "waitForElementEditable" => "editable",
                    _ => "not editable",
                };
                self.wait_until(limit, &format!("{target} to be {state}"), || {
                    let target = target.clone();
                    async move {
                        let (using, v) = locator_in(&target, ctx);
                        let found = wd.find_all(using, &v).await?;
                        let Some(el) = found.first() else {
                            // Gone counts as hidden, but not as "not editable".
                            return Ok(name == "waitForElementNotVisible");
                        };
                        Ok(match name {
                            "waitForElementVisible" => wd.is_displayed(el).await?,
                            "waitForElementNotVisible" => !wd.is_displayed(el).await?,
                            "waitForElementEditable" => Self::is_editable(wd, native, el).await?,
                            _ => !Self::is_editable(wd, native, el).await?,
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
        assert_eq!(special_keys("${KEY_HOME}${KEY_PAGE_DOWN}"), "\u{E011}\u{E00F}");
    }

    #[test]
    fn maps_mobile_locators() {
        fn n(t: &str) -> (&'static str, String) {
            locator_in(t, Mode::Native)
        }
        assert_eq!(n("accessibility id=Login"), ("accessibility id", "Login".into()));
        assert_eq!(n("accessibilityId=Login"), ("accessibility id", "Login".into()));
        assert_eq!(n("Login"), ("accessibility id", "Login".into()), "a bare word is an accessibility id");
        assert_eq!(n("id=com.shop:id/user"), ("id", "com.shop:id/user".into()));
        assert_eq!(n("name=Done"), ("name", "Done".into()));
        assert_eq!(n("class=android.widget.Button"), ("class name", "android.widget.Button".into()));
        assert_eq!(n("//XCUIElementTypeButton"), ("xpath", "//XCUIElementTypeButton".into()));
        assert_eq!(n("xpath=//*[@text='OK']"), ("xpath", "//*[@text='OK']".into()));
        let ui = r#"new UiSelector().text("Wi‑Fi")"#;
        assert_eq!(n(&format!("-android uiautomator={ui}")), ("-android uiautomator", ui.into()));
        assert_eq!(n(&format!("uiautomator={ui}")), ("-android uiautomator", ui.into()));
        // The predicate's own "==" stays in the value.
        assert_eq!(n("-ios predicate string=label == 'OK'"), ("-ios predicate string", "label == 'OK'".into()));
        assert_eq!(n("predicate=name BEGINSWITH 'Cell'"), ("-ios predicate string", "name BEGINSWITH 'Cell'".into()));
        let chain = ("-ios class chain", "**/XCUIElementTypeCell[1]".to_string());
        assert_eq!(n("-ios class chain=**/XCUIElementTypeCell[1]"), chain);
        assert_eq!(n("classChain=**/XCUIElementTypeCell[1]"), chain);
        // In a page, id= and bare words stay CSS, as in Selenium IDE.
        assert_eq!(locator("id=user"), ("css selector", "[id=\"user\"]".into()));
        assert_eq!(locator("class=x"), ("css selector", "[id=\"class=x\"]".into()));
    }

    #[test]
    fn parses_mobile_scripts_and_distances() {
        assert_eq!(script_args("return 1").unwrap(), ("return 1".to_string(), vec![]));
        assert_eq!(script_args("mobile: hideKeyboard").unwrap(), ("mobile: hideKeyboard".to_string(), vec![]));
        assert_eq!(
            script_args(r#"mobile: swipeGesture {"direction": "up", "percent": 0.5}"#).unwrap(),
            ("mobile: swipeGesture".to_string(), vec![json!({"direction": "up", "percent": 0.5})])
        );
        assert!(script_args("mobile: swipeGesture {nope").is_err());
        assert_eq!(distance("", Some(800), 400).unwrap(), 400);
        assert_eq!(distance("120", None, 150).unwrap(), 120);
        assert_eq!(distance("25%", Some(800), 0).unwrap(), 200);
        assert!(distance("far", None, 0).is_err());
        assert_eq!(finger_direction("scrollDown"), Some((0, -1)), "scrolling down pushes content up");
        assert_eq!(finger_direction("swipeRight"), Some((1, 0)));
    }

    #[test]
    fn drags_end_exactly_where_asked() {
        let a = super::super::webdriver::drag_actions(json!("viewport"), 200, 600, 3, -401);
        let moves = a["actions"][0]["actions"].as_array().unwrap();
        let (dx, dy) = moves.iter().skip(2).filter(|m| m["type"] == "pointerMove").fold((0, 0), |(x, y), m| {
            (x + m["x"].as_i64().unwrap(), y + m["y"].as_i64().unwrap())
        });
        assert_eq!((dx, dy), (3, -401));
        assert_eq!(a["actions"][0]["parameters"]["pointerType"], "touch");
    }

    use super::super::fake_webdriver::FakeWebDriver;
    use super::super::side::SideTest;

    fn test_of(commands: &[(&str, &str, &str)]) -> SideTest {
        SideTest {
            name: "t".into(),
            commands: commands.iter().map(|(c, t, v)| SideCommand::new(c, t, v)).collect(),
            ..Default::default()
        }
    }

    async fn run_on(fake: &FakeWebDriver, mode: Mode, commands: &[(&str, &str, &str)]) -> RunOutcome {
        let shots = tempfile::tempdir().unwrap();
        let wd = Session::attach(&fake.url, "s1").unwrap();
        Runner::new(&wd, "http://shop.test", Duration::from_millis(300), shots.path())
            .in_context(mode)
            .run(&test_of(commands))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn runs_a_native_app_test_through_appium() {
        let fake = FakeWebDriver::start(|method, path, body| match (method, path) {
            ("GET", "/element/e1/text") => Some(json!("Welcome, bob")),
            ("GET", "/element/e1/attribute/checked") => Some(json!("false")),
            ("POST", "/element") if body["value"] == "Missing" => {
                Some(json!({"error": "no such element", "message": "nothing"}))
            }
            _ => None,
        });
        let out = run_on(
            &fake,
            Mode::Native,
            &[
                ("open", "", ""),
                ("tap", "Login", ""),
                ("type", "id=com.shop:id/user", "bob"),
                ("hideKeyboard", "", ""),
                ("check", "accessibilityId=Remember me", ""),
                ("swipeUp", "", ""),
                ("scrollDown", "id=list", "100"),
                ("executeScript", r#"mobile: scrollGesture {"direction": "down"}"#, ""),
                ("back", "", ""),
                ("assertText", "-android uiautomator=new UiSelector().index(0)", "Welcome, bob"),
                ("verifyElementPresent", "Missing", ""),
                ("assertTitle", "Shop", ""),
                ("click", "never reached", ""),
            ],
        )
        .await;
        let failed: Vec<_> =
            out.steps.iter().filter(|s| !s.ok).map(|s| (s.command.as_str(), s.error.clone())).collect();
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert_eq!(failed[0].0, "verifyElementPresent", "soft failure, the run goes on");
        assert!(failed[0].1.as_deref().unwrap().contains("element \"Missing\" not found"), "{failed:?}");
        assert_eq!(failed[1].0, "assertTitle");
        assert_eq!(failed[1].1.as_deref(), Some("assertTitle needs a web page and doesn't work in a native app"));
        assert_eq!(out.steps.len(), 12, "stops at the hard failure");
        assert!(!out.passed);

        let finds: Vec<(String, String)> = fake
            .bodies("POST", "/element")
            .iter()
            .map(|b| (b["using"].as_str().unwrap().into(), b["value"].as_str().unwrap().into()))
            .collect();
        assert_eq!(finds[0], ("accessibility id".into(), "Login".into()));
        assert_eq!(finds[1], ("id".into(), "com.shop:id/user".into()));
        assert_eq!(finds[2], ("accessibility id".into(), "Remember me".into()));
        assert!(finds.contains(&("-android uiautomator".into(), "new UiSelector().index(0)".into())));
        assert_eq!(fake.bodies("POST", "/element/e1/value"), vec![json!({"text": "bob"})]);
        // Unchecked (Android's checked attribute), so check taps it.
        assert_eq!(fake.bodies("POST", "/element/e1/click").len(), 2);
        assert_eq!(fake.bodies("POST", "/back").len(), 1);
        assert!(fake.bodies("POST", "/url").is_empty(), "an empty open does nothing in an app");

        let scripts: Vec<Value> = fake.bodies("POST", "/execute/sync");
        assert_eq!(scripts[0], json!({"script": "mobile: hideKeyboard", "args": [{}]}));
        assert_eq!(scripts[1], json!({"script": "mobile: scrollGesture", "args": [{"direction": "down"}]}));
        assert_eq!(scripts.len(), 2, "no page scripts (console capture, diagnostics) in an app");

        // swipeUp on the 400×800 screen: from (200, 600) up by half the screen.
        let actions = fake.bodies("POST", "/actions");
        let swipe = &actions[0]["actions"][0]["actions"];
        assert_eq!(swipe[0]["origin"], "viewport");
        assert_eq!((swipe[0]["x"].as_i64(), swipe[0]["y"].as_i64()), (Some(200), Some(600)));
        let dy: i64 = swipe.as_array().unwrap()[2..10].iter().map(|m| m["y"].as_i64().unwrap()).sum();
        assert_eq!(dy, -400);
        // scrollDown on an element: starts on it, finger moves up 100 px.
        let scroll = &actions[1]["actions"][0]["actions"];
        assert_eq!(scroll[0]["origin"], json!({ELEMENT: "e1"}));
        let dy: i64 = scroll.as_array().unwrap()[2..10].iter().map(|m| m["y"].as_i64().unwrap()).sum();
        assert_eq!(dy, -100);
        assert!(out.final_url.is_empty() && out.title.is_empty());
    }

    const ELEMENT: &str = "element-6066-11e4-a52e-4f735466cecf";

    #[tokio::test]
    async fn runs_web_commands_and_reports_each_step() {
        let fake = FakeWebDriver::start(|method, path, body| match (method, path) {
            ("POST", "/execute/sync") if body["script"].as_str().unwrap().contains("selectedOptions") => {
                Some(json!("Large"))
            }
            ("POST", "/execute/sync") if body["script"] == "return arguments[0].value;" => Some(json!("l")),
            ("POST", "/execute/sync") if body["script"].as_str().unwrap().contains("innerWidth") => {
                Some(json!([390, 844]))
            }
            ("POST", "/elements") if body["value"] == "//li" => Some(json!([{ELEMENT: "a"}, {ELEMENT: "b"}])),
            ("GET", "/element/e1/enabled") => Some(json!(true)),
            ("GET", "/element/e1/property/value") => Some(json!("bob")),
            _ => None,
        });
        let out = run_on(
            &fake,
            Mode::Web,
            &[
                ("open", "/cart", ""),
                ("select", "id=size", "label=Large"),
                ("assertSelectedLabel", "id=size", "Large"),
                ("assertSelectedValue", "id=size", "l"),
                ("verifyNotSelectedValue", "id=size", "l"),
                ("storeXpathCount", "xpath=//li", "n"),
                ("verify", "n", "2"),
                ("storeValue", "id=user", "who"),
                ("assert", "who", "bob"),
                ("assertEditable", "id=user", ""),
                ("verifyNotEditable", "id=user", ""),
                ("swipeUp", "", "50%"),
                ("frobnicate", "", ""),
            ],
        )
        .await;
        let errors: Vec<_> =
            out.steps.iter().filter_map(|s| s.error.as_deref().map(|e| (s.command.as_str(), e))).collect();
        assert_eq!(errors.len(), 3, "{errors:?}");
        let want = "selected value of id=size is Some(\"l\"), expected anything but \"l\"";
        assert_eq!(errors[0], ("verifyNotSelectedValue", want));
        assert_eq!(errors[1], ("verifyNotEditable", "id=user is editable"));
        assert!(errors[2].1.starts_with("unsupported command \"frobnicate\" (supported: open, click"));
        // The verify* failure was soft; the assert* one stopped the run.
        assert_eq!(out.steps.len(), 13, "verify* failures are soft");

        assert_eq!(fake.bodies("POST", "/url"), vec![json!({"url": "http://shop.test/cart"})]);
        let option = fake.bodies("POST", "/element/e1/element");
        assert_eq!(option, vec![json!({"using": "xpath", "value": ".//option[normalize-space(.)='Large']"})]);
        // A page swipe is sized from the viewport, not the window.
        assert!(fake.bodies("GET", "/window/rect").is_empty());
    }

    #[tokio::test]
    async fn web_type_clears_controlled_inputs_via_prototype_setter_with_fallback() {
        // When CLEAR_WEB_SCRIPT handles an <input>/<textarea> (returns true), skip W3C /clear
        // so React's _valueTracker isn't bypassed, then send_keys.
        let fake = FakeWebDriver::start(|method, path, body| match (method, path) {
            ("POST", "/execute/sync") if body["script"] == CLEAR_WEB_SCRIPT => Some(json!(true)),
            _ => None,
        });
        let out = run_on(&fake, Mode::Web, &[("type", "css=[data-testid=files-search]", "secure")]).await;
        assert!(out.passed, "{:?}", out.first_failure());
        let clear_scripts: Vec<_> = fake
            .bodies("POST", "/execute/sync")
            .into_iter()
            .filter(|b| b["script"] == CLEAR_WEB_SCRIPT)
            .collect();
        assert_eq!(clear_scripts.len(), 1);
        assert_eq!(clear_scripts[0]["args"], json!([{ELEMENT: "e1"}]));
        assert!(fake.bodies("POST", "/element/e1/clear").is_empty());
        assert_eq!(fake.bodies("POST", "/element/e1/value"), vec![json!({"text": "secure"})]);

        // When CLEAR_WEB_SCRIPT returns false (contenteditable, file, disabled, hidden),
        // fall back to W3C /clear before send_keys.
        let fallback = FakeWebDriver::start(|method, path, body| match (method, path) {
            ("POST", "/execute/sync") if body["script"] == CLEAR_WEB_SCRIPT => Some(json!(false)),
            _ => None,
        });
        let out = run_on(&fallback, Mode::Web, &[("type", "css=.cm-content", "hello")]).await;
        assert!(out.passed, "{:?}", out.first_failure());
        assert_eq!(fallback.bodies("POST", "/element/e1/clear").len(), 1);
        assert_eq!(fallback.bodies("POST", "/element/e1/value"), vec![json!({"text": "hello"})]);
    }

    #[test]
    fn parses_step_selections() {
        let s = Steps::parse("3").unwrap();
        assert!(s.contains(3) && !s.contains(2) && !s.contains(4));
        let s = Steps::parse(" 2-4, 7 ,9-").unwrap();
        assert_eq!(s.first(), 2);
        assert!([2, 3, 4, 7, 9, 50].iter().all(|&n| s.contains(n)));
        assert!([1, 5, 6, 8].iter().all(|&n| !s.contains(n)));
        assert_eq!(s.to_string(), "2-4,7,9-");
        for bad in ["", "0", "x", "5-2", "-3", "1,,a"] {
            assert!(Steps::parse(bad).is_err(), "{bad:?}");
        }
    }

    async fn run_steps(steps: &str, setup: bool) -> Result<RunOutcome> {
        let fake = FakeWebDriver::start(|_, _, _| None);
        let shots = tempfile::tempdir().unwrap();
        let wd = Session::attach(&fake.url, "s1").unwrap();
        let test = test_of(&[
            ("open", "/", ""),
            ("click", "id=a", ""),
            ("// a note", "", ""),
            ("type", "id=b", "x"),
            ("click", "id=c", ""),
        ]);
        Runner::new(&wd, "http://shop.test", Duration::from_millis(300), shots.path())
            .with_steps(Some(Steps::parse(steps).unwrap()), setup)
            .run(&test)
            .await
    }

    #[tokio::test]
    async fn runs_only_the_selected_steps_on_a_kept_page() {
        let out = run_steps("4", false).await.unwrap();
        let ran: Vec<_> = out.steps.iter().map(|s| (s.index, s.setup)).collect();
        assert_eq!(ran, [(3, false)]);
        assert!(out.passed);
    }

    #[tokio::test]
    async fn replays_earlier_steps_as_setup_on_a_fresh_browser() {
        let out = run_steps("4", true).await.unwrap();
        let ran: Vec<_> = out.steps.iter().map(|s| (s.index, s.setup)).collect();
        assert_eq!(ran, [(0, true), (1, true), (3, false)], "the comment is skipped, step 5 isn't run");
    }

    #[tokio::test]
    async fn a_selection_with_nothing_to_run_is_an_error() {
        let err = run_steps("3", true).await.unwrap_err().to_string();
        assert!(err.contains("no step 3"), "{err}");
        assert!(run_steps("9", false).await.is_err());
    }
}
