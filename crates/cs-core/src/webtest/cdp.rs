//! The WebDriver-shaped commands the runner uses, done with the Chrome
//! DevTools Protocol through the extension (`--target external`).
//!
//! Elements live in the page: lookups (css=, xpath=, linkText=, and id=/name=
//! which the runner turns into CSS) run in page JavaScript and register the
//! element in `window.__csx`; its id is what `Element` holds. A navigation
//! drops the registry, so old ids become "stale element reference" (retried
//! by the runner like over WebDriver). Clicks, hovers and keys are real input
//! events (`Input.dispatchMouseEvent`, `Input.insertText`, `Input.dispatchKeyEvent`).
//! Errors carry W3C codes (`WdError`), so the runner's retries work unchanged.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};

use super::external::ExtLink;
use super::webdriver::{ELEMENT_KEY, Element, WdError};

const CALL: Duration = Duration::from_secs(30);
const NAVIGATE: Duration = Duration::from_secs(60);

/// Shared helpers for every page script: the element registry and locators.
const PRELUDE: &str = r##"
const K = "element-6066-11e4-a52e-4f735466cecf";
if (!window.__csx) Object.defineProperty(window, "__csx", {value: {n: 0, m: new Map(), w: new WeakMap()}, enumerable: false});
const R = window.__csx;
const fail = (code, msg) => { const e = new Error(msg); e.__cs = code; throw e; };
const get = id => {
  const el = R.m.get(id);
  if (!el) fail("stale element reference", "element " + id + " is not on this page any more (it navigated or re-rendered)");
  if (!el.isConnected) fail("stale element reference", "element " + id + " is no longer attached to the page");
  return el;
};
const put = el => { let id = R.w.get(el); if (!id) { id = "x" + (++R.n); R.w.set(el, id); R.m.set(id, el); } return id; };
const inn = v => Array.isArray(v) ? v.map(inn)
  : (v && typeof v === "object") ? (typeof v[K] === "string" ? get(v[K]) : Object.fromEntries(Object.entries(v).map(([k, x]) => [k, inn(x)])))
  : v;
const out = (v, d) => {
  if (v === undefined || v === null || d > 20) return null;
  if (v instanceof Element) return {[K]: put(v)};
  if (v instanceof NodeList || v instanceof HTMLCollection) v = [...v];
  if (Array.isArray(v)) return v.map(x => out(x, d + 1));
  if (typeof v === "function" || typeof v === "symbol") return null;
  if (typeof v === "bigint") return String(v);
  if (typeof v === "number" && !isFinite(v)) return null;
  if (typeof v === "object") {
    if (v === window || v instanceof Node || v instanceof Window) return null;
    const o = {}; for (const k of Object.keys(v)) o[k] = out(v[k], d + 1); return o;
  }
  return v;
};
const norm = s => (s || "").replace(/\s+/g, " ").trim();
const find = (using, value, root, all) => {
  root = root || document;
  let r = [];
  if (using === "css selector") {
    try { r = all ? [...root.querySelectorAll(value)] : [root.querySelector(value)]; }
    catch (e) { fail("invalid selector", "bad CSS selector " + JSON.stringify(value) + ": " + e.message); }
  } else if (using === "xpath") {
    let s;
    try { s = document.evaluate(value, root, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null); }
    catch (e) { fail("invalid selector", "bad XPath " + JSON.stringify(value) + ": " + e.message); }
    for (let i = 0; i < s.snapshotLength; i++) { const n = s.snapshotItem(i); if (n instanceof Element) r.push(n); }
  } else if (using === "link text" || using === "partial link text") {
    const want = norm(value);
    r = [...root.querySelectorAll("a")].filter(a => using === "link text" ? norm(a.innerText) === want : norm(a.innerText).includes(want));
  } else {
    fail("invalid argument", "the " + using + " locator is for phones (Appium); on --target external use css=, xpath=, id=, name= or linkText=");
  }
  r = r.filter(Boolean);
  if (all) return r;
  return r[0] || fail("no such element", "no element matches " + using + " " + JSON.stringify(value));
};
const visible = el => {
  const t = el instanceof HTMLOptionElement ? (el.closest("select") || el) : el;
  if (typeof t.checkVisibility === "function" && !t.checkVisibility({visibilityProperty: true})) return false;
  const r = t.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
};
const describe = el => el.tagName.toLowerCase() + (el.id ? "#" + el.id : "") + (el.className && typeof el.className === "string" ? "." + el.className.trim().split(/\s+/).join(".") : "");
"##;

/// Scroll an element into view and return the point a click should hit.
/// With `arguments[1]`, fail if another element covers that point.
const POINT_SCRIPT: &str = r##"
const el = arguments[0];
if (el instanceof HTMLOptionElement) {
  const s = el.closest("select");
  if (el.disabled || (s && s.disabled)) fail("element not interactable", "the option is disabled");
  el.selected = true;
  if (s) { s.dispatchEvent(new Event("input", {bubbles: true})); s.dispatchEvent(new Event("change", {bubbles: true})); }
  return {done: true};
}
el.scrollIntoView({block: "center", inline: "center", behavior: "instant"});
const rects = el.getClientRects();
if (!rects.length || !visible(el)) fail("element not interactable", "element " + describe(el) + " isn't visible");
const r = rects[0];
const x = Math.min(Math.max(r.left + r.width / 2, 0), innerWidth - 1), y = Math.min(Math.max(r.top + r.height / 2, 0), innerHeight - 1);
if (arguments[1]) {
  const hit = document.elementFromPoint(x, y);
  if (!hit) fail("element not interactable", "element " + describe(el) + " is outside the window");
  const root = el.getRootNode();
  const ok = hit === el || el.contains(hit) || (root instanceof ShadowRoot && root.host.contains(hit)) || (hit.shadowRoot && hit.shadowRoot.contains(el))
    || (hit instanceof HTMLLabelElement && hit.control === el);
  if (!ok) fail("element click intercepted", "element " + describe(el) + " is covered by " + describe(hit) + ", which would get the click");
}
return {x, y, hidden: document.visibilityState === "hidden"};
"##;

const CLEAR_SCRIPT: &str = r##"
const el = arguments[0];
if (el.isContentEditable) { el.focus(); el.textContent = ""; el.dispatchEvent(new Event("input", {bubbles: true})); return null; }
if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) fail("invalid element state", "only inputs, textareas and contenteditable elements can be cleared, not " + describe(el));
if (el.disabled || el.readOnly) fail("invalid element state", "element " + describe(el) + " is disabled or read-only");
el.focus();
const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
Object.getOwnPropertyDescriptor(proto, "value").set.call(el, "");
el.dispatchEvent(new Event("input", {bubbles: true}));
el.dispatchEvent(new Event("change", {bubbles: true}));
return null;
"##;

/// Focus an element for typing, caret at the end. Returns "file" for file inputs.
const FOCUS_SCRIPT: &str = r##"
const el = arguments[0];
if (el instanceof HTMLInputElement && el.type === "file") return "file";
el.scrollIntoView({block: "center", behavior: "instant"});
if (el.disabled) fail("element not interactable", "element " + describe(el) + " is disabled");
if (document.activeElement !== el) el.focus();
if (document.activeElement !== el && !el.contains(document.activeElement) && !(el.shadowRoot && el.shadowRoot.activeElement))
  fail("element not interactable", "element " + describe(el) + " can't take keyboard focus");
try { if (typeof el.value === "string" && el.setSelectionRange) el.setSelectionRange(el.value.length, el.value.length); } catch (e) {}
return "ok";
"##;

const TEXT_SCRIPT: &str = r##"
const el = arguments[0];
if (!(el instanceof HTMLElement)) return (el.textContent || "").trim();
if (!visible(el)) return "";
return el.innerText.trim();
"##;

const SELECTED_SCRIPT: &str = r##"
const e = arguments[0];
if (e instanceof HTMLInputElement && (e.type === "checkbox" || e.type === "radio")) return e.checked;
if (e instanceof HTMLOptionElement) return e.selected;
return false;
"##;

/// The key a WebDriver key code stands for: (key, code, keyCode, text).
fn special_key(c: char) -> Option<(&'static str, &'static str, i64, &'static str)> {
    Some(match c {
        '\u{E006}' | '\u{E007}' => ("Enter", "Enter", 13, "\r"),
        '\u{E004}' => ("Tab", "Tab", 9, ""),
        '\u{E00C}' => ("Escape", "Escape", 27, ""),
        '\u{E003}' => ("Backspace", "Backspace", 8, ""),
        '\u{E017}' => ("Delete", "Delete", 46, ""),
        '\u{E013}' => ("ArrowUp", "ArrowUp", 38, ""),
        '\u{E015}' => ("ArrowDown", "ArrowDown", 40, ""),
        '\u{E012}' => ("ArrowLeft", "ArrowLeft", 37, ""),
        '\u{E014}' => ("ArrowRight", "ArrowRight", 39, ""),
        '\u{E011}' => ("Home", "Home", 36, ""),
        '\u{E010}' => ("End", "End", 35, ""),
        '\u{E00E}' => ("PageUp", "PageUp", 33, ""),
        '\u{E00F}' => ("PageDown", "PageDown", 34, ""),
        '\u{E00D}' => (" ", "Space", 32, " "),
        _ => return None,
    })
}

/// Split typed text into plain runs and special keys.
fn key_runs(text: &str) -> Vec<std::result::Result<String, char>> {
    let mut out = Vec::new();
    let mut run = String::new();
    for c in text.chars() {
        if special_key(c).is_some() {
            if !run.is_empty() {
                out.push(Ok(std::mem::take(&mut run)));
            }
            out.push(Err(c));
        } else if ('\u{E000}'..='\u{F8FF}').contains(&c) {
            // Another WebDriver key (modifiers, F-keys): not on external yet.
            out.push(Err(c));
        } else {
            run.push(c);
        }
    }
    if !run.is_empty() {
        out.push(Ok(run));
    }
    out
}

/// The error for a command external can't do.
pub fn unsupported(what: &str) -> anyhow::Error {
    anyhow!("{what} isn't supported on --target external (the extension drives one desktop Chrome tab)")
}

/// Errors that mean the page was swapped mid-call (navigation): retry like a stale element.
fn context_gone(msg: &str) -> bool {
    msg.contains("Execution context was destroyed")
        || msg.contains("Cannot find context")
        || msg.contains("Inspected target navigated")
        || msg.contains("Cannot find default execution context")
}

impl ExtLink {
    pub async fn cdp(&self, method: &str, params: Value) -> Result<Value> {
        self.call("cdp", json!({"method": method, "params": params}), CALL).await.map_err(|e| {
            let msg = format!("{e:#}");
            if context_gone(&msg) {
                WdError { code: "stale element reference".into(), message: msg }.into()
            } else {
                e
            }
        })
    }

    /// Run `body` as a function (`return` allowed, `arguments` = `args`) in the
    /// page, awaiting a returned promise. Element arguments and results use the
    /// W3C element key.
    pub async fn run_js(&self, body: &str, args: Vec<Value>) -> Result<Value> {
        let expression = format!(
            "(async () => {{ {PRELUDE}\ntry {{ const __a = inn({}); const __r = await (function () {{\n{body}\n}}).apply(window, __a); \
             return {{ok: true, v: out(__r, 0)}}; }} catch (e) {{ return {{ok: false, code: (e && e.__cs) || \"javascript error\", \
             msg: (e && e.message !== undefined) ? String(e.message) : String(e)}}; }} }})()",
            Value::Array(args)
        );
        let r = self
            .cdp(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true, "userGesture": true}),
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            // A syntax error in the script itself.
            let msg = ex["exception"]["description"].as_str().or(ex["text"].as_str()).unwrap_or("script failed");
            return Err(WdError { code: "javascript error".into(), message: msg.to_string() }.into());
        }
        let v = &r["result"]["value"];
        if v["ok"] == true {
            Ok(v["v"].clone())
        } else if v["ok"] == false {
            Err(WdError {
                code: v["code"].as_str().unwrap_or("javascript error").to_string(),
                message: v["msg"].as_str().unwrap_or_default().to_string(),
            }
            .into())
        } else {
            bail!("the page gave no result (got {})", r["result"])
        }
    }

    async fn wait_loaded(&self, limit: Duration) -> Result<()> {
        let deadline = Instant::now() + limit;
        loop {
            match self.run_js("return document.readyState;", vec![]).await {
                Ok(v) if v == "complete" => return Ok(()),
                Err(e) if e.downcast_ref::<super::external::Detached>().is_some() => return Err(e),
                _ => {}
            }
            if Instant::now() >= deadline {
                bail!("the page didn't finish loading within {} s", limit.as_secs());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub async fn goto(&self, url: &str) -> Result<()> {
        self.call("navigate", json!({"url": url}), NAVIGATE).await.with_context(|| format!("opening {url}"))?;
        self.wait_loaded(NAVIGATE).await
    }

    pub async fn back(&self) -> Result<()> {
        self.run_js("history.back();", vec![]).await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.wait_loaded(NAVIGATE).await
    }

    pub async fn current_url(&self) -> Result<String> {
        Ok(self.run_js("return location.href;", vec![]).await?.as_str().unwrap_or_default().to_string())
    }

    pub async fn title(&self) -> Result<String> {
        Ok(self.run_js("return document.title;", vec![]).await?.as_str().unwrap_or_default().to_string())
    }

    fn element(v: &Value) -> Result<Element> {
        v[ELEMENT_KEY].as_str().map(|s| Element(s.to_string())).context("the page returned no element")
    }

    fn arg(el: &Element) -> Value {
        json!({ELEMENT_KEY: el.0})
    }

    pub async fn find(&self, using: &str, value: &str) -> Result<Element> {
        Self::element(&self.run_js("return find(arguments[0], arguments[1], null, false);", vec![json!(using), json!(value)]).await?)
    }

    pub async fn find_all(&self, using: &str, value: &str) -> Result<Vec<Element>> {
        let v = self.run_js("return find(arguments[0], arguments[1], null, true);", vec![json!(using), json!(value)]).await?;
        v.as_array().into_iter().flatten().map(Self::element).collect()
    }

    pub async fn find_in(&self, parent: &Element, using: &str, value: &str) -> Result<Element> {
        Self::element(
            &self
                .run_js("return find(arguments[0], arguments[1], arguments[2], false);", vec![json!(using), json!(value), Self::arg(parent)])
                .await?,
        )
    }

    /// Where to click `el`, or None when the script already did the job (an <option>).
    async fn point(&self, el: &Element, hit_test: bool) -> Result<Option<(f64, f64)>> {
        let p = self.run_js(POINT_SCRIPT, vec![Self::arg(el), json!(hit_test)]).await?;
        if p["done"] == true {
            return Ok(None);
        }
        if p["hidden"] == true {
            // A background tab renders no frames, and Chrome acks mouse moves
            // on a frame, so each one would stall ~5 s. Show the test tab.
            self.cdp("Page.bringToFront", json!({})).await?;
        }
        Ok(Some((p["x"].as_f64().context("no x")?, p["y"].as_f64().context("no y")?)))
    }

    async fn mouse(&self, kind: &str, x: f64, y: f64, click_count: i64) -> Result<()> {
        let mut p = json!({"type": kind, "x": x, "y": y, "button": "none", "buttons": 0, "clickCount": 0});
        if kind != "mouseMoved" {
            p["button"] = json!("left");
            p["buttons"] = json!(if kind == "mousePressed" { 1 } else { 0 });
            p["clickCount"] = json!(click_count);
        }
        self.cdp("Input.dispatchMouseEvent", p).await.map(|_| ())
    }

    pub async fn click(&self, el: &Element) -> Result<()> {
        let Some((x, y)) = self.point(el, true).await? else { return Ok(()) };
        self.mouse("mouseMoved", x, y, 0).await?;
        self.mouse("mousePressed", x, y, 1).await?;
        self.mouse("mouseReleased", x, y, 1).await
    }

    /// Hover over an element, optionally double-clicking it.
    pub async fn pointer(&self, el: &Element, double_click: bool) -> Result<()> {
        let Some((x, y)) = self.point(el, double_click).await? else { return Ok(()) };
        self.mouse("mouseMoved", x, y, 0).await?;
        if double_click {
            for n in [1, 2] {
                self.mouse("mousePressed", x, y, n).await?;
                self.mouse("mouseReleased", x, y, n).await?;
            }
        }
        Ok(())
    }

    pub async fn clear(&self, el: &Element) -> Result<()> {
        self.run_js(CLEAR_SCRIPT, vec![Self::arg(el)]).await.map(|_| ())
    }

    pub async fn send_keys(&self, el: &Element, text: &str) -> Result<()> {
        if self.run_js(FOCUS_SCRIPT, vec![Self::arg(el)]).await? == "file" {
            return self.set_files(el, text).await;
        }
        for run in key_runs(text) {
            match run {
                Ok(s) => {
                    self.cdp("Input.insertText", json!({"text": s})).await?;
                }
                Err(c) => {
                    let (key, code, kc, txt) = special_key(c).ok_or_else(|| {
                        unsupported(&format!("the WebDriver key U+{:04X} (modifiers and function keys)", c as u32))
                    })?;
                    let mut down = json!({"type": if txt.is_empty() { "rawKeyDown" } else { "keyDown" }, "key": key, "code": code,
                        "windowsVirtualKeyCode": kc, "nativeVirtualKeyCode": kc});
                    if !txt.is_empty() {
                        down["text"] = json!(txt);
                        down["unmodifiedText"] = json!(txt);
                    }
                    self.cdp("Input.dispatchKeyEvent", down).await?;
                    self.cdp(
                        "Input.dispatchKeyEvent",
                        json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": kc, "nativeVirtualKeyCode": kc}),
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    /// Typing into a file input picks files (one path per line), as in Selenium.
    async fn set_files(&self, el: &Element, paths: &str) -> Result<()> {
        let r = self
            .cdp(
                "Runtime.evaluate",
                json!({"expression": format!("window.__csx && window.__csx.m.get({})", json!(el.0)), "returnByValue": false}),
            )
            .await?;
        let object_id = r["result"]["objectId"].as_str().context("the file input is gone")?;
        let files: Vec<&str> = paths.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        self.cdp("DOM.setFileInputFiles", json!({"files": files, "objectId": object_id})).await.map(|_| ())
    }

    pub async fn text(&self, el: &Element) -> Result<String> {
        Ok(self.run_js(TEXT_SCRIPT, vec![Self::arg(el)]).await?.as_str().unwrap_or_default().to_string())
    }

    pub async fn property(&self, el: &Element, name: &str) -> Result<Value> {
        self.run_js("return arguments[0][arguments[1]];", vec![Self::arg(el), json!(name)]).await
    }

    pub async fn attribute(&self, el: &Element, name: &str) -> Result<Option<String>> {
        let v = self.run_js("return arguments[0].getAttribute(arguments[1]);", vec![Self::arg(el), json!(name)]).await?;
        Ok(v.as_str().map(String::from))
    }

    pub async fn is_displayed(&self, el: &Element) -> Result<bool> {
        Ok(self.run_js("return visible(arguments[0]);", vec![Self::arg(el)]).await? == true)
    }

    pub async fn is_enabled(&self, el: &Element) -> Result<bool> {
        Ok(self.run_js("return !arguments[0].matches(':disabled');", vec![Self::arg(el)]).await? == true)
    }

    pub async fn is_selected(&self, el: &Element) -> Result<bool> {
        Ok(self.run_js(SELECTED_SCRIPT, vec![Self::arg(el)]).await? == true)
    }

    pub async fn execute(&self, script: &str, args: Vec<Value>) -> Result<Value> {
        self.run_js(script, args).await
    }

    /// The script ends by calling its last argument, as in WebDriver.
    pub async fn execute_async(&self, script: &str, args: Vec<Value>) -> Result<Value> {
        let body = format!(
            "const __args = Array.from(arguments); return new Promise((resolve, reject) => {{ \
             const t = setTimeout(() => reject(Object.assign(new Error('the async script did not call back within 30 s'), {{__cs: 'script timeout'}})), 30000); \
             __args.push(v => {{ clearTimeout(t); resolve(v); }}); \
             try {{ (function () {{\n{script}\n}}).apply(window, __args); }} catch (e) {{ clearTimeout(t); reject(e); }} }});"
        );
        self.run_js(&body, args).await
    }

    pub async fn screenshot(&self) -> Result<Vec<u8>> {
        let v = self.call("screenshot", json!({"format": "png"}), CALL).await?;
        base64::engine::general_purpose::STANDARD
            .decode(v["data"].as_str().context("the screenshot had no data")?)
            .context("decoding the screenshot")
    }

    /// The page's viewport size through Emulation (the window itself stays).
    pub async fn set_window_size(&self, width: u32, height: u32) -> Result<()> {
        self.cdp(
            "Emulation.setDeviceMetricsOverride",
            json!({"width": width, "height": height, "deviceScaleFactor": 0, "mobile": false}),
        )
        .await
        .map(|_| ())
    }

    pub async fn window_size(&self) -> Result<(i64, i64)> {
        let v = self.run_js("return [innerWidth, innerHeight];", vec![]).await?;
        Ok((v[0].as_i64().unwrap_or_default(), v[1].as_i64().unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_text_and_keys() {
        let runs = key_runs("bob\u{E007}x\u{E004}\u{E009}");
        assert_eq!(runs, vec![Ok("bob".into()), Err('\u{E007}'), Ok("x".into()), Err('\u{E004}'), Err('\u{E009}')]);
        assert_eq!(special_key('\u{E007}').unwrap().0, "Enter");
        assert!(special_key('\u{E009}').is_none(), "Control isn't mapped");
        assert!(unsupported("swipeUp").to_string().contains("isn't supported on --target external"));
        assert!(context_gone("Execution context was destroyed."));
    }

    #[test]
    fn prelude_names_the_w3c_element_key() {
        assert!(PRELUDE.contains(ELEMENT_KEY));
    }
}
