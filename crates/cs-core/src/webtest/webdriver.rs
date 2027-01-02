//! Minimal W3C WebDriver client (works with chromedriver, safaridriver,
//! geckodriver, Selenium Grid and Appium).

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};

pub(crate) const ELEMENT_KEY: &str = "element-6066-11e4-a52e-4f735466cecf";

/// A WebDriver error with its W3C error code, e.g. "no such element".
#[derive(Debug)]
pub struct WdError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for WdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message.lines().next().unwrap_or_default())
    }
}

impl std::error::Error for WdError {}

/// Errors worth retrying while a page is still settling.
pub fn is_transient(e: &anyhow::Error) -> bool {
    e.downcast_ref::<WdError>().is_some_and(|w| {
        matches!(
            w.code.as_str(),
            "no such element" | "stale element reference" | "element click intercepted" | "element not interactable"
        )
    })
}

#[derive(Debug, Clone)]
pub struct Element(pub String);

pub struct Session {
    /// Set for `--target remote`: the calls go to the person's Chrome
    /// through the extension (CDP, see `cdp.rs`) instead of WebDriver.
    ext: Option<std::sync::Arc<super::remote::ExtLink>>,
    http: reqwest::Client,
    base: String,
    pub server: String,
    pub id: String,
    /// An Appium session on iOS (XCUITest), native app or Safari.
    pub ios: bool,
}

impl Session {
    pub async fn new(server: &str, capabilities: Value) -> Result<Self> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
        let server = server.trim_end_matches('/').to_string();
        let resp = http
            .post(format!("{server}/session"))
            .json(&json!({"capabilities": {"alwaysMatch": capabilities}}))
            // Appium may first install its helper app (WebDriverAgent, the
            // UiAutomator2 server) on the device, which takes minutes.
            .timeout(Duration::from_secs(600))
            .send()
            .await
            .with_context(|| format!("cannot reach WebDriver at {server}"))?;
        let value = unwrap_response(resp).await?;
        let id = value["sessionId"].as_str().context("WebDriver returned no sessionId")?;
        let ios = capabilities["platformName"].as_str().is_some_and(|p| p.eq_ignore_ascii_case("ios"));
        Ok(Self { ext: None, http, base: format!("{server}/session/{id}"), id: id.to_string(), server, ios })
    }

    /// Join a session someone else started (the Commonshell app's shared browser).
    pub fn attach(server: &str, id: &str) -> Result<Self> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
        let server = server.trim_end_matches('/').to_string();
        Ok(Self { ext: None, http, base: format!("{server}/session/{id}"), id: id.to_string(), server, ios: false })
    }

    /// A tab of the person's Chrome, through the Commonshell extension.
    pub fn external(link: std::sync::Arc<super::remote::ExtLink>) -> Self {
        Self {
            ext: Some(link),
            http: reqwest::Client::new(),
            base: String::new(),
            server: "chrome-extension".into(),
            id: "external".into(),
            ios: false,
        }
    }

    /// Why the session is over before it was closed (the extension detached:
    /// tab closed, stopped by the person, ...). Always None over WebDriver.
    pub fn ended(&self) -> Option<String> {
        self.ext.as_ref().and_then(|x| x.ended())
    }

    /// Show the run's progress in the remote browser's extension (no-op elsewhere).
    pub fn progress(&self, event: &serde_json::Value) {
        let shown = matches!(event["type"].as_str(), Some("run_start" | "step" | "run_end"));
        if let (Some(x), true) = (&self.ext, shown) {
            x.progress(event.clone());
        }
    }

    /// A Chrome DevTools Protocol command (chromedriver, or the extension).
    pub async fn cdp(&self, cmd: &str, params: Value) -> Result<Value> {
        if let Some(x) = &self.ext {
            return x.cdp(cmd, params).await;
        }
        self.post("/goog/cdp/execute", json!({"cmd": cmd, "params": params})).await
    }

    async fn cmd(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut req = self.http.request(method, format!("{}{path}", self.base));
        if let Some(b) = body {
            req = req.json(&b);
        }
        unwrap_response(req.send().await.context("WebDriver request failed")?).await
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.cmd(reqwest::Method::GET, path, None).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.cmd(reqwest::Method::POST, path, Some(body)).await
    }

    /// The page source: HTML, or a native app's element tree (XML) under Appium.
    pub async fn source(&self) -> Result<String> {
        Ok(self.get("/source").await?.as_str().unwrap_or_default().to_string())
    }

    /// A GET of Appium's own endpoints under the session, e.g. `/appium/device/current_activity`.
    pub async fn appium_get(&self, path: &str) -> Result<Value> {
        self.get(path).await
    }

    pub async fn close(&self) -> Result<()> {
        if let Some(x) = &self.ext {
            x.close().await;
            return Ok(());
        }
        self.cmd(reqwest::Method::DELETE, "", None).await.map(|_| ())
    }

    pub async fn goto(&self, url: &str) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.goto(url).await;
        }
        self.post("/url", json!({"url": url})).await.map(|_| ())
    }

    pub async fn current_url(&self) -> Result<String> {
        if let Some(x) = &self.ext {
            return x.current_url().await;
        }
        Ok(self.get("/url").await?.as_str().unwrap_or_default().to_string())
    }

    pub async fn title(&self) -> Result<String> {
        if let Some(x) = &self.ext {
            return x.title().await;
        }
        Ok(self.get("/title").await?.as_str().unwrap_or_default().to_string())
    }

    pub async fn find(&self, using: &str, value: &str) -> Result<Element> {
        if let Some(x) = &self.ext {
            return x.find(using, value).await;
        }
        element_id(&self.post("/element", json!({"using": using, "value": value})).await?)
    }

    pub async fn find_all(&self, using: &str, value: &str) -> Result<Vec<Element>> {
        if let Some(x) = &self.ext {
            return x.find_all(using, value).await;
        }
        let v = self.post("/elements", json!({"using": using, "value": value})).await?;
        v.as_array().into_iter().flatten().map(element_id).collect()
    }

    pub async fn find_in(&self, parent: &Element, using: &str, value: &str) -> Result<Element> {
        if let Some(x) = &self.ext {
            return x.find_in(parent, using, value).await;
        }
        element_id(
            &self.post(&format!("/element/{}/element", parent.0), json!({"using": using, "value": value})).await?,
        )
    }

    pub async fn click(&self, el: &Element) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.click(el).await;
        }
        self.post(&format!("/element/{}/click", el.0), json!({})).await.map(|_| ())
    }

    pub async fn clear(&self, el: &Element) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.clear(el).await;
        }
        self.post(&format!("/element/{}/clear", el.0), json!({})).await.map(|_| ())
    }

    pub async fn send_keys(&self, el: &Element, text: &str) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.send_keys(el, text).await;
        }
        self.post(&format!("/element/{}/value", el.0), json!({"text": text})).await.map(|_| ())
    }

    pub async fn text(&self, el: &Element) -> Result<String> {
        if let Some(x) = &self.ext {
            return x.text(el).await;
        }
        Ok(self.get(&format!("/element/{}/text", el.0)).await?.as_str().unwrap_or_default().to_string())
    }

    pub async fn property(&self, el: &Element, name: &str) -> Result<Value> {
        if let Some(x) = &self.ext {
            return x.property(el, name).await;
        }
        self.get(&format!("/element/{}/property/{name}", el.0)).await
    }

    pub async fn attribute(&self, el: &Element, name: &str) -> Result<Option<String>> {
        if let Some(x) = &self.ext {
            return x.attribute(el, name).await;
        }
        Ok(self.get(&format!("/element/{}/attribute/{name}", el.0)).await?.as_str().map(String::from))
    }

    pub async fn is_displayed(&self, el: &Element) -> Result<bool> {
        if let Some(x) = &self.ext {
            return x.is_displayed(el).await;
        }
        Ok(self.get(&format!("/element/{}/displayed", el.0)).await?.as_bool().unwrap_or(false))
    }

    pub async fn is_enabled(&self, el: &Element) -> Result<bool> {
        if let Some(x) = &self.ext {
            return x.is_enabled(el).await;
        }
        Ok(self.get(&format!("/element/{}/enabled", el.0)).await?.as_bool().unwrap_or(false))
    }

    pub async fn is_selected(&self, el: &Element) -> Result<bool> {
        if let Some(x) = &self.ext {
            return x.is_selected(el).await;
        }
        Ok(self.get(&format!("/element/{}/selected", el.0)).await?.as_bool().unwrap_or(false))
    }

    /// Run a script as a function body (`return` allowed), like Selenium IDE does.
    pub async fn execute(&self, script: &str, args: Vec<Value>) -> Result<Value> {
        if let Some(x) = &self.ext {
            return x.execute(script, args).await;
        }
        self.post("/execute/sync", json!({"script": script, "args": args})).await
    }

    pub fn element_arg(el: &Element) -> Value {
        json!({ELEMENT_KEY: el.0})
    }

    pub async fn screenshot(&self) -> Result<Vec<u8>> {
        if let Some(x) = &self.ext {
            return x.screenshot().await;
        }
        let b64 = self.get("/screenshot").await?;
        base64::engine::general_purpose::STANDARD
            .decode(b64.as_str().context("screenshot was not a string")?)
            .context("decoding screenshot")
    }

    /// Every window (tab) of the session, in the order they opened.
    pub async fn window_handles(&self) -> Result<Vec<String>> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("switching windows"));
        }
        let v = self.get("/window/handles").await?;
        Ok(v.as_array().map(|a| a.iter().filter_map(|h| h.as_str().map(String::from)).collect()).unwrap_or_default())
    }

    /// The window (tab) commands go to.
    pub async fn window_handle(&self) -> Result<String> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("switching windows"));
        }
        Ok(self.get("/window").await?.as_str().unwrap_or_default().to_string())
    }

    pub async fn switch_to_window(&self, handle: &str) -> Result<()> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("switching windows"));
        }
        self.post("/window", json!({"handle": handle})).await.map(|_| ())
    }

    /// Open a blank tab (not switched to) and return its handle.
    pub async fn new_tab(&self) -> Result<String> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("opening tabs"));
        }
        let v = self.post("/window/new", json!({"type": "tab"})).await?;
        Ok(v["handle"].as_str().context("WebDriver returned no window handle")?.to_string())
    }

    /// Close the current window (tab).
    pub async fn close_window(&self) -> Result<()> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("closing windows"));
        }
        self.cmd(reqwest::Method::DELETE, "/window", None).await.map(|_| ())
    }

    pub async fn set_window_size(&self, width: u32, height: u32) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.set_window_size(width, height).await;
        }
        self.post("/window/rect", json!({"width": width, "height": height})).await.map(|_| ())
    }

    /// The focused element.
    pub async fn active(&self) -> Result<Element> {
        if let Some(x) = &self.ext {
            return element_id(&x.execute("return document.activeElement;", vec![]).await?);
        }
        element_id(&self.get("/element/active").await?)
    }

    /// Tap (touch) or click (mouse) at a point of the viewport, in CSS pixels.
    pub async fn tap_at(&self, x: i64, y: i64, touch: bool) -> Result<()> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("tapping at a point"));
        }
        let (id, kind) = if touch { ("finger", "touch") } else { ("mouse", "mouse") };
        let actions = [
            json!({"type": "pointerMove", "duration": 0, "origin": "viewport", "x": x, "y": y}),
            json!({"type": "pointerDown", "button": 0}),
            json!({"type": "pointerUp", "button": 0}),
        ];
        self.post(
            "/actions",
            json!({"actions": [{"type": "pointer", "id": id, "parameters": {"pointerType": kind}, "actions": actions}]}),
        )
        .await?;
        self.cmd(reqwest::Method::DELETE, "/actions", None).await.map(|_| ())
    }

    /// Move the mouse to an element, optionally double-clicking it.
    pub async fn pointer(&self, el: &Element, double_click: bool) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.pointer(el, double_click).await;
        }
        let mut actions =
            vec![json!({"type": "pointerMove", "duration": 0, "origin": {ELEMENT_KEY: el.0}, "x": 0, "y": 0})];
        if double_click {
            for _ in 0..2 {
                actions.push(json!({"type": "pointerDown", "button": 0}));
                actions.push(json!({"type": "pointerUp", "button": 0}));
            }
        }
        self.post(
            "/actions",
            json!({"actions": [{"type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"}, "actions": actions}]}),
        )
        .await
        .map(|_| ())
    }

    /// Touch-drag horizontally from the element's center by `dx` pixels.
    pub async fn swipe(&self, el: &Element, dx: i64) -> Result<()> {
        self.drag(Self::element_arg(el), 0, 0, dx, 0).await
    }

    /// Touch-drag from `(x, y)` by `(dx, dy)` pixels. `origin` is an element
    /// (`x, y` are offsets from its center) or `"viewport"`.
    pub async fn drag(&self, origin: Value, x: i64, y: i64, dx: i64, dy: i64) -> Result<()> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("touch swipes and scrolls (swipe*, scroll*)"));
        }
        self.post("/actions", drag_actions(origin, x, y, dx, dy)).await?;
        self.cmd(reqwest::Method::DELETE, "/actions", None).await.map(|_| ())
    }

    /// The window's size (on a phone in a native app, the screen's).
    pub async fn window_size(&self) -> Result<(i64, i64)> {
        if let Some(x) = &self.ext {
            return x.window_size().await;
        }
        let r = self.get("/window/rect").await?;
        let n = |k: &str| r[k].as_f64().map(|v| v as i64).context("WebDriver returned no window size");
        Ok((n("width")?, n("height")?))
    }

    /// The browser's back button, or Android's system back.
    pub async fn back(&self) -> Result<()> {
        if let Some(x) = &self.ext {
            return x.back().await;
        }
        self.post("/back", json!({})).await.map(|_| ())
    }

    /// Hide the on-screen keyboard (Appium only).
    pub async fn hide_keyboard(&self) -> Result<()> {
        if self.ext.is_some() {
            return Err(super::cdp::unsupported("hideKeyboard"));
        }
        if self.execute("mobile: hideKeyboard", vec![json!({})]).await.is_ok() {
            return Ok(());
        }
        // iOS (XCUITest) can't always tell how an app dismisses its keyboard;
        // it can when told which keys to tap. Never "Cancel": that clears a search.
        let keys = json!({"keys": ["Done", "Search", "Return", "return", "Go", "Next"]});
        self.execute("mobile: hideKeyboard", vec![keys]).await.map(|_| ())
    }

    /// Run an asynchronous script; it finishes by calling its last argument.
    pub async fn execute_async(&self, script: &str, args: Vec<Value>) -> Result<Value> {
        if let Some(x) = &self.ext {
            return x.execute_async(script, args).await;
        }
        self.post("/execute/async", json!({"script": script, "args": args})).await
    }

    /// Browser console entries (chromedriver's legacy log endpoint); empty if unsupported.
    pub async fn browser_log(&self) -> Vec<Value> {
        if self.ext.is_some() {
            return Vec::new();
        }
        match self.post("/se/log", json!({"type": "browser"})).await {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        }
    }
}

/// A one-finger touch drag as W3C actions, in 8 moves.
pub fn drag_actions(origin: Value, x: i64, y: i64, dx: i64, dy: i64) -> Value {
    let steps = 8;
    let mut actions = vec![
        json!({"type": "pointerMove", "duration": 0, "origin": origin, "x": x, "y": y}),
        json!({"type": "pointerDown", "button": 0}),
    ];
    for i in 0..steps {
        // Spread any remainder so the finger ends exactly `dx, dy` away.
        let part = |d: i64| d * (i + 1) / steps - d * i / steps;
        actions.push(json!({"type": "pointerMove", "duration": 30, "origin": "pointer", "x": part(dx), "y": part(dy)}));
    }
    actions.push(json!({"type": "pointerUp", "button": 0}));
    let finger = json!({"type": "pointer", "id": "finger", "parameters": {"pointerType": "touch"}, "actions": actions});
    json!({"actions": [finger]})
}

fn element_id(v: &Value) -> Result<Element> {
    v[ELEMENT_KEY].as_str().map(|s| Element(s.to_string())).ok_or_else(|| anyhow!("WebDriver returned no element"))
}

async fn unwrap_response(resp: reqwest::Response) -> Result<Value> {
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    let value = body.get("value").cloned().unwrap_or(Value::Null);
    if let Some(code) = value.get("error").and_then(Value::as_str) {
        let message = value["message"].as_str().unwrap_or_default().to_string();
        return Err(WdError { code: code.to_string(), message }.into());
    }
    if !status.is_success() {
        bail!("WebDriver returned HTTP {status}");
    }
    Ok(value)
}
