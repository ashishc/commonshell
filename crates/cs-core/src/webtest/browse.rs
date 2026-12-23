//! The microbrowser's shared browser: one desktop Chrome that the user drives
//! by hand from Commonshell (mouse, keyboard and wheel go in as real input
//! events) and Claude drives with .side files (`cs test --shared-browser`,
//! which joins the same session through `browser.json`). The user's clicks and
//! typing are recorded as Selenium IDE commands in `browser-recording.side`,
//! so Claude can read what they did and a session can be saved as a test.
//! The user can also take screenshots and record video of it (`captures/`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, oneshot};

use super::driver::{self, Driver};
use super::movie::MovieWriter;
use super::side::{SideCommand, SideProject, SideTest};
use super::webdriver::Session;
use crate::config::{self, TestConfig};

/// A recorded step, as in a .side file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Step {
    pub command: String,
    pub target: String,
    pub value: String,
}

pub struct Browser {
    // Field order matters: the session closes before the driver process stops.
    session: Arc<Session>,
    _driver: Driver,
    steps: Vec<Step>,
    /// The last click landed on something you can type into.
    editable: bool,
    /// What the mouse went down on, until it comes up.
    pressed: Option<String>,
    recording: Option<Recorder>,
    /// How much bigger the window is than the page, once measured.
    window_frame: Option<(f64, f64)>,
    /// The tabs seen so far, to notice one a link opens.
    tabs: Vec<String>,
    /// Keep watching for a tab opened by a recent click/key until this deadline,
    /// in case Chrome takes longer than `SETTLE` to register the new target.
    watch_new_tab: Option<Instant>,
    /// A page narrower than Chrome's narrowest window, emulated.
    emulated: Option<(u32, u32)>,
}

/// Chrome's narrowest window; narrower pages are emulated.
const NARROWEST: u32 = 500;

/// A video being recorded: frames are captured by their own task, alongside
/// whatever the user or Claude does in the browser.
struct Recorder {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<PathBuf>>,
    started: Instant,
}

/// About ten frames a second; a recording stops by itself after this long.
const FRAME_EVERY: Duration = Duration::from_millis(100);
pub(crate) const MAX_RECORDING: Duration = Duration::from_secs(30 * 60);

/// Where screenshots and videos go.
pub fn captures_dir() -> Result<PathBuf> {
    let dir = config::data_dir()?.join("captures");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(crate) fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d at %H.%M.%S").to_string()
}

/// The default window; full screen resizes it to fit.
pub const DEFAULT_SIZE: (u32, u32) = (1280, 800);
/// Wait this long after an action before the screenshot, so the page can react.
const SETTLE: Duration = Duration::from_millis(250);
/// Keep checking for a tab opened by a user click/key for this long on polls.
const NEW_TAB_WINDOW: Duration = Duration::from_secs(15);
/// Bound `Page.captureScreenshot` in `state()` so a stalled frame on a newly
/// opened tab still returns updated tabs/url/title instead of hanging 120 s.
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(6);
/// Bound graceful WebDriver session shutdown; Driver::drop kills it if stuck.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(4);

/// How `cs test --shared-browser` finds the browser: its WebDriver server and session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shared {
    pub webdriver: String,
    pub session: String,
}

pub fn shared_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("browser.json"))
}

pub fn recording_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("browser-recording.side"))
}

/// The browser open in Commonshell, if any.
pub fn shared() -> Result<Shared> {
    let bytes = std::fs::read(shared_path()?).map_err(|_| {
        anyhow::anyhow!("no shared browser is open; open one in Commonshell (Microbrowser → Browse) first")
    })?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Find what's at a point of the viewport (given as fractions) and a locator
/// for it: id, test id, name, link text, unique text, else a CSS path. Also
/// returns the clamped pixel point `(x, y)` so mouse down/up need one round trip.
const LOCATE_AT: &str = r#"
const [fx, fy] = arguments;
const w = innerWidth || 1, h = innerHeight || 1;
const x = Math.min(1, Math.max(0, fx)) * w;
const y = Math.min(1, Math.max(0, fy)) * h;
const hit = document.elementFromPoint(fx * innerWidth, fy * innerHeight);
if (!hit) return { x, y, target: null, editable: false };
const el = hit.closest('a,button,input,textarea,select,label,summary,[role=button],[role=link],[onclick],[data-testid]') || hit;
// A tap on the page itself, not on anything in it: nothing to record.
if (el === document.body || el === document.documentElement) return { x, y, target: null, editable: false };
const FIELD = 'input,textarea,select,[contenteditable],[contenteditable] *';
// A form inside an embedded page (sign-in widgets often come from another site):
// look inside when the frame is readable; when it isn't, a tap there is most likely
// for typing, so the keyboard is offered.
if (el.tagName === 'IFRAME' || el.tagName === 'FRAME') {
  let inner = null;
  try {
    const r = el.getBoundingClientRect();
    inner = el.contentDocument && el.contentDocument.elementFromPoint(fx * innerWidth - r.left, fy * innerHeight - r.top);
  } catch (e) {}
  return { x, y, target: window.__csLocate(el), editable: inner ? inner.matches(FIELD) : true };
}
return { x, y, target: window.__csLocate(el), editable: el.matches(FIELD) };
"#;

/// Defines `window.__csLocate` on the page (again after each navigation).
pub(crate) const LOCATOR: &str = r#"
if (!window.__csLocate) {
const uniq = (s) => { try { return document.querySelectorAll(s).length === 1; } catch (_) { return false; } };
const xuniq = (x) => document.evaluate('count(' + x + ')', document, null, XPathResult.NUMBER_TYPE, null).numberValue === 1;
window.__csLocate = (e) => {
  const tag = e.tagName.toLowerCase();
  if (e.id && uniq('#' + CSS.escape(e.id))) return 'id=' + e.id;
  const tid = e.getAttribute('data-testid');
  if (tid && uniq('[data-testid="' + tid + '"]')) return 'css=[data-testid="' + tid + '"]';
  const name = e.getAttribute('name');
  if (name && uniq('[name="' + name + '"]')) return 'name=' + name;
  const text = (e.innerText || '').trim().replace(/\s+/g, ' ');
  if (tag === 'a' && text && text.length < 60 && [...document.links].filter((a) => (a.innerText || '').trim().replace(/\s+/g, ' ') === text).length === 1) return 'linkText=' + text;
  if (text && text.length < 60 && !text.includes("'")) {
    const x = '//' + tag + "[normalize-space()='" + text + "']";
    if (xuniq(x)) return 'xpath=' + x;
  }
  const parts = [];
  for (let c = e; c && c.nodeType === 1 && c !== document.body; c = c.parentElement) {
    if (c.id && uniq('#' + CSS.escape(c.id))) { parts.unshift('#' + CSS.escape(c.id)); break; }
    let s = c.tagName.toLowerCase();
    const same = c.parentElement ? [...c.parentElement.children].filter((x) => x.tagName === c.tagName) : [];
    if (same.length > 1) s += ':nth-of-type(' + (same.indexOf(c) + 1) + ')';
    parts.unshift(s);
    if (!c.parentElement || c.parentElement === document.body) { parts.unshift('body'); break; }
  }
  return 'css=' + parts.join(' > ');
};
}
"#;

const ACTIVE: &str = r#"
const el = document.activeElement;
if (!el || el === document.body) return null;
return { target: window.__csLocate(el), value: el.value ?? el.innerText ?? '' };
"#;

impl Browser {
    pub async fn open(cfg: &TestConfig, url: &str) -> Result<Self> {
        let driver = driver::start(cfg).await?;
        let mut caps = driver::capabilities(cfg, &driver.browser, false, false);
        // Like the user's own browser: cookies, sign-ins and solved challenges
        // stay between sessions, instead of every visit looking brand new.
        if cfg.capabilities.is_none()
            && let Some(args) = caps["goog:chromeOptions"]["args"].as_array_mut()
        {
            let profile = config::data_dir()?.join("browser-profile");
            std::fs::create_dir_all(&profile)?;
            args.push(json!(format!("--user-data-dir={}", profile.display())));
        }
        let session = Session::new(&driver.url, caps).await?;
        // It's Chrome; say so plainly rather than "HeadlessChrome".
        if let Ok(ua) = session.execute("return navigator.userAgent;", vec![]).await
            && let Some(ua) = ua.as_str().filter(|u| u.contains("HeadlessChrome"))
        {
            let ua = ua.replace("HeadlessChrome", "Chrome");
            let _ = session.cdp("Emulation.setUserAgentOverride", json!({"userAgent": ua})).await;
        }
        let shared = Shared { webdriver: session.server.clone(), session: session.id.clone() };
        write_private(&shared_path()?, &serde_json::to_vec_pretty(&shared)?)?;
        let mut b = Self {
            session: Arc::new(session),
            _driver: driver,
            steps: Vec::new(),
            editable: false,
            pressed: None,
            recording: None,
            window_frame: None,
            tabs: Vec::new(),
            watch_new_tab: None,
            emulated: None,
        };
        b.tabs = b.session.window_handles().await.unwrap_or_default();
        b.set_viewport(DEFAULT_SIZE.0, DEFAULT_SIZE.1).await?;
        let _ = b.session.cdp("Page.bringToFront", json!({})).await;
        b.goto(url).await?;
        Ok(b)
    }

    async fn goto(&mut self, url: &str) -> Result<()> {
        let url = normalize(url);
        self.session.goto(&url).await?;
        self.record("open", &url, "");
        self.editable = false;
        Ok(())
    }

    fn record(&mut self, command: &str, target: &str, value: &str) {
        self.steps.push(Step { command: command.into(), target: target.into(), value: value.into() });
        self.save_recording();
    }

    /// Keep `browser-recording.side` current, for Claude to read.
    fn save_recording(&self) {
        if let (Ok(path), Ok(bytes)) = (recording_path(), serde_json::to_vec_pretty(&self.to_side("recorded by hand")))
        {
            let _ = std::fs::write(path, bytes);
        }
    }

    async fn locator(&self) -> Result<()> {
        self.session.execute(LOCATOR, vec![]).await.map(|_| ())
    }

    /// The viewport in CSS pixels.
    async fn viewport(&self) -> Result<(f64, f64)> {
        let v = self.session.execute("return [innerWidth, innerHeight];", vec![]).await?;
        Ok((v[0].as_f64().unwrap_or(1.0), v[1].as_f64().unwrap_or(1.0)))
    }

    /// Size the window so the page itself is `width`×`height`: the window adds
    /// its own frame, even headless. Measured once, then resizes are one step,
    /// with no in-between size (which would show in a recording).
    async fn set_viewport(&mut self, width: u32, height: u32) -> Result<()> {
        if width < NARROWEST {
            // Chrome won't make a window this narrow: the window stays at its
            // narrowest and the page is emulated at a phone's size.
            self.size_window(NARROWEST, height).await?;
            self.emulated = Some((width, height));
            return self.emulate().await;
        }
        if self.emulated.take().is_some() {
            self.session.cdp("Emulation.clearDeviceMetricsOverride", json!({})).await?;
        }
        self.size_window(width, height).await
    }

    /// Show the page at the emulated size, if one is set (each tab needs it).
    async fn emulate(&self) -> Result<()> {
        if let Some((width, height)) = self.emulated {
            self.session
                .cdp(
                    "Emulation.setDeviceMetricsOverride",
                    // Not `mobile`: that lays out pages without a viewport tag 980
                    // pixels wide and zooms out, so clicks would miss.
                    json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false}),
                )
                .await?;
        }
        Ok(())
    }

    async fn size_window(&mut self, width: u32, height: u32) -> Result<()> {
        let (fw, fh) = match self.window_frame {
            Some(f) => f,
            None => {
                self.session.set_window_size(width, height).await?;
                let (w, h) = self.viewport().await?;
                let f = (width as f64 - w, height as f64 - h);
                self.window_frame = Some(f);
                f
            }
        };
        if fw.abs() >= 1.0 || fh.abs() >= 1.0 || self.viewport().await? != (width as f64, height as f64) {
            self.session.set_window_size((width as f64 + fw) as u32, (height as f64 + fh) as u32).await?;
        }
        Ok(())
    }

    async fn point(&self, fx: f64, fy: f64) -> Result<(f64, f64)> {
        let (w, h) = self.viewport().await?;
        Ok((fx.clamp(0.0, 1.0) * w, fy.clamp(0.0, 1.0) * h))
    }

    async fn mouse(&self, kind: &str, x: f64, y: f64, extra: Value) -> Result<()> {
        let mut params = json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
        if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        self.session.cdp("Input.dispatchMouseEvent", params).await.map(|_| ())
    }

    async fn locate_at(&self, fx: f64, fy: f64) -> Result<((f64, f64), Value)> {
        let script = format!("{LOCATOR}\n{LOCATE_AT}");
        let hit = self.session.execute(&script, vec![json!(fx), json!(fy)]).await?;
        let x = hit["x"].as_f64().unwrap_or(0.0);
        let y = hit["y"].as_f64().unwrap_or(0.0);
        Ok(((x, y), hit))
    }

    /// Mouse button down at a point (fractions of the viewport). What's there
    /// is remembered, so a click (down and up on the same element) can be recorded.
    async fn mouse_down(&mut self, fx: f64, fy: f64) -> Result<()> {
        let ((x, y), hit) = self.locate_at(fx, fy).await?;
        self.mouse("mousePressed", x, y, json!({})).await?;
        self.editable = hit["editable"].as_bool().unwrap_or(false);
        self.pressed = hit["target"].as_str().map(String::from);
        Ok(())
    }

    /// A click, as browsers count one: down and up on the same element.
    async fn mouse_up(&mut self, fx: f64, fy: f64) -> Result<()> {
        let ((x, y), released_on) = self.locate_at(fx, fy).await?;
        self.mouse("mouseReleased", x, y, json!({})).await?;
        if let Some(target) = self.pressed.take()
            && released_on["target"].as_str() == Some(target.as_str())
        {
            self.record("click", &target, "");
        }
        Ok(())
    }

    /// Typed text goes to whatever has focus, like a keyboard. Typing more
    /// into the same field updates its one `type` step with the whole value.
    async fn text(&mut self, text: &str) -> Result<()> {
        self.session.cdp("Input.insertText", json!({"text": text})).await?;
        self.record_value().await
    }

    async fn key(&mut self, key: &str) -> Result<()> {
        if key == "SelectAll" {
            let p = json!({"type": "rawKeyDown", "key": "a", "code": "KeyA", "windowsVirtualKeyCode": 65, "commands": ["selectAll"]});
            self.session.cdp("Input.dispatchKeyEvent", p).await?;
            return Ok(());
        }
        let (code, vk, record) = match key {
            "Enter" => ("Enter", 13, Some("${KEY_ENTER}")),
            "Tab" => ("Tab", 9, Some("${KEY_TAB}")),
            "Backspace" => ("Backspace", 8, None),
            "Delete" => ("Delete", 46, None),
            "Escape" => ("Escape", 27, None),
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" => (key, arrow(key), None),
            "Home" => ("Home", 36, None),
            "End" => ("End", 35, None),
            "PageUp" => ("PageUp", 33, None),
            "PageDown" => ("PageDown", 34, None),
            other => bail!("unknown key {other:?}"),
        };
        self.locator().await?;
        let focused = self.session.execute(ACTIVE, vec![]).await?;
        let mut down = json!({"type": "rawKeyDown", "key": key, "code": code, "windowsVirtualKeyCode": vk});
        if key == "Enter" {
            down["type"] = json!("keyDown");
            down["text"] = json!("\r");
        }
        self.session.cdp("Input.dispatchKeyEvent", down).await?;
        self.session
            .cdp(
                "Input.dispatchKeyEvent",
                json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk}),
            )
            .await?;
        // Only keys aimed at a field are part of a test.
        let Some(target) = focused["target"].as_str().map(String::from) else {
            return Ok(());
        };
        match record {
            Some(name) => self.record("sendKeys", &target, name),
            None if matches!(key, "Backspace" | "Delete") => self.record_value().await?,
            None => {}
        }
        Ok(())
    }

    async fn record_value(&mut self) -> Result<()> {
        self.locator().await?;
        let focused = self.session.execute(ACTIVE, vec![]).await?;
        let (Some(target), value) = (focused["target"].as_str(), focused["value"].as_str().unwrap_or_default()) else {
            return Ok(());
        };
        match self.steps.last_mut() {
            Some(last) if last.command == "type" && last.target == target => {
                last.value = value.to_string();
                self.save_recording();
            }
            _ => self.record("type", target, value),
        }
        Ok(())
    }

    /// The wheel, at a point (fractions), by CSS pixels: scrolls whatever is
    /// under the pointer, as in a browser.
    async fn wheel(&self, fx: f64, fy: f64, dx: f64, dy: f64) -> Result<()> {
        let (x, y) = self.point(fx, fy).await?;
        self.mouse("mouseWheel", x, y, json!({"button": "none", "deltaX": dx, "deltaY": dy})).await
    }

    /// A full-size PNG of what the page shows now.
    async fn screenshot(&self) -> Result<PathBuf> {
        let shot = self.session.cdp("Page.captureScreenshot", json!({"format": "png"})).await?;
        let png = base64::engine::general_purpose::STANDARD.decode(shot["data"].as_str().unwrap_or_default())?;
        let path = captures_dir()?.join(format!("Screenshot {}.png", stamp()));
        std::fs::write(&path, png)?;
        Ok(path)
    }

    fn start_recording(&mut self) -> Result<()> {
        if self.recording.is_some() {
            return Ok(());
        }
        let mov = captures_dir()?.join(format!("Recording {}.mov", stamp()));
        let session = self.session.clone();
        let (stop, mut stopped) = oneshot::channel();
        let started = Instant::now();
        let task = tokio::spawn(async move {
            let mut writer: Option<MovieWriter> = None;
            let mut first_size = (0, 0);
            let mut tick = tokio::time::interval(FRAME_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    _ = tick.tick() => {}
                }
                if started.elapsed() > MAX_RECORDING {
                    break;
                }
                let at = started.elapsed().as_millis() as u32;
                // A missed frame (page navigating) just means the last one shows longer.
                let Ok(shot) = session.cdp("Page.captureScreenshot", json!({"format": "jpeg", "quality": 80})).await
                else {
                    continue;
                };
                let Ok(jpeg) =
                    base64::engine::general_purpose::STANDARD.decode(shot["data"].as_str().unwrap_or_default())
                else {
                    continue;
                };
                let size = jpeg_size(&jpeg).unwrap_or((1280, 800));
                if writer.is_none() {
                    writer = Some(MovieWriter::create(&mov, size.0, size.1)?);
                    first_size = size;
                }
                // Every frame must be the same size; a stray one (the window
                // resized anyway) is skipped and the last frame shows longer.
                if size != first_size {
                    continue;
                }
                if let Some(w) = writer.as_mut()
                    && w.frame(&jpeg, at).is_err()
                {
                    break;
                }
            }
            let writer = writer.context("nothing was recorded")?;
            let mov = writer.finish(started.elapsed().as_millis() as u32)?;
            Ok(tokio::task::spawn_blocking(move || to_mp4(&mov)).await?)
        });
        self.recording = Some(Recorder { stop, task, started });
        Ok(())
    }

    /// Stop recording and return the video file, if one was recording.
    async fn stop_recording(&mut self) -> Result<Option<PathBuf>> {
        let Some(r) = self.recording.take() else {
            return Ok(None);
        };
        let _ = r.stop.send(());
        Ok(Some(r.task.await??))
    }

    /// Switch WebDriver to `handle` and activate its compositor surface so
    /// headless Chrome renders frames immediately instead of throttling it.
    async fn activate_tab(&self, handle: &str) -> Result<()> {
        self.session.switch_to_window(handle).await?;
        let _ = self.session.cdp("Page.bringToFront", json!({})).await;
        Ok(())
    }

    /// The tabs, for the tab strip: handle, title, address, and the one showing.
    async fn tab_list(&self, active_url: &str, active_title: &str) -> Result<Vec<Value>> {
        let handles = self.session.window_handles().await?;
        let current = self.session.window_handle().await.unwrap_or_default();
        // Tabs in the background answer through DevTools, whose target ids are
        // chromedriver's window handles.
        let targets = self.session.cdp("Target.getTargets", json!({})).await.unwrap_or_default();
        let infos = targets["targetInfos"].as_array().cloned().unwrap_or_default();
        Ok(handles
            .iter()
            .map(|h| {
                let info = infos.iter().find(|t| t["targetId"].as_str().is_some_and(|id| h.ends_with(id)));
                let active = *h == current;
                let mut title = info.and_then(|i| i["title"].as_str()).unwrap_or_default();
                let mut url = info.and_then(|i| i["url"].as_str()).unwrap_or_default();
                if active {
                    if !active_title.is_empty() {
                        title = active_title;
                    }
                    if !active_url.is_empty() {
                        url = active_url;
                    }
                }
                json!({
                    "id": h,
                    "title": title,
                    "url": url,
                    "active": active,
                })
            })
            .collect())
    }

    /// A link or script opened a tab (`target=_blank`, `window.open`): show
    /// it, as a browser would. Returns whether it switched to a new tab.
    async fn follow_new_tab(&mut self) -> Result<bool> {
        let handles = self.session.window_handles().await?;
        let mut switched = false;
        if let Some(new) = handles.iter().rev().find(|h| !self.tabs.contains(h)) {
            self.activate_tab(new).await?;
            self.editable = false;
            self.emulate().await?;
            switched = true;
        }
        self.tabs = handles;
        Ok(switched)
    }

    /// Open a tab and show it, on `url` if given (else blank, for an address).
    async fn new_tab(&mut self, url: Option<&str>) -> Result<()> {
        self.watch_new_tab = None;
        let handle = self.session.new_tab().await?;
        self.activate_tab(&handle).await?;
        self.tabs.push(handle);
        self.editable = false;
        self.emulate().await?;
        if let Some(url) = url {
            self.goto(url).await?;
        }
        Ok(())
    }

    async fn switch_tab(&mut self, id: &str) -> Result<()> {
        self.watch_new_tab = None;
        if !self.session.window_handles().await?.iter().any(|h| h == id) {
            bail!("that tab is closed");
        }
        self.activate_tab(id).await?;
        self.editable = false;
        self.emulate().await
    }

    /// Close a tab; the one before it shows next. False when it was the last.
    async fn close_tab(&mut self, id: &str) -> Result<bool> {
        self.watch_new_tab = None;
        let handles = self.session.window_handles().await?;
        let Some(at) = handles.iter().position(|h| h == id) else { bail!("that tab is closed") };
        if handles.len() == 1 {
            return Ok(false);
        }
        let current = self.session.window_handle().await.unwrap_or_default();
        self.session.switch_to_window(id).await?;
        self.session.close_window().await?;
        let rest: Vec<String> = handles.into_iter().filter(|h| h != id).collect();
        let next = if current != id && rest.contains(&current) { current } else { rest[at.saturating_sub(1)].clone() };
        self.activate_tab(&next).await?;
        self.tabs = rest;
        self.editable = false;
        self.emulate().await?;
        Ok(true)
    }

    /// The browser state with a fresh JPEG of the viewport.
    pub async fn state(&self) -> Result<Value> {
        // Read metadata before capturing the screenshot so a newly opened tab
        // has a moment to commit its first frame, and so tab/url/title updates
        // still reach the UI if a screenshot transiently stalls.
        let (w, h) = self.viewport().await.unwrap_or((0.0, 0.0));
        let url = self.session.current_url().await.unwrap_or_default();
        let title = self.session.title().await.unwrap_or_default();
        let tabs = self.tab_list(&url, &title).await.unwrap_or_default();
        let frame = match tokio::time::timeout(
            SCREENSHOT_TIMEOUT,
            self.session.cdp(
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": 72, "optimizeForSpeed": true}),
            ),
        )
        .await
        {
            Ok(Ok(shot)) => shot["data"]
                .as_str()
                .filter(|d| !d.is_empty())
                .map(|d| format!("data:image/jpeg;base64,{d}")),
            Ok(Err(e)) => {
                eprintln!("browse: Page.captureScreenshot failed: {e:#}");
                None
            }
            Err(_) => {
                eprintln!("browse: Page.captureScreenshot timed out after {}s", SCREENSHOT_TIMEOUT.as_secs());
                None
            }
        };
        let mut out = json!({
            "open": true,
            "url": url,
            "title": title,
            "editable": self.editable,
            "steps": self.steps,
            "viewport": [w, h],
            "recording": self.recording.as_ref().map(|r| r.started.elapsed().as_secs_f64()),
            "tabs": tabs,
        });
        if let Some(frame) = frame {
            out["frame"] = json!(frame);
        }
        Ok(out)
    }

    /// The recorded steps as a one-test .side project.
    pub fn to_side(&self, name: &str) -> SideProject {
        let base = self.steps.iter().find(|s| s.command == "open").map(|s| origin(&s.target)).unwrap_or_default();
        let commands = self
            .steps
            .iter()
            .map(|s| {
                let target = match s.command.as_str() {
                    // Pages on the same site are relative to the project URL.
                    "open" if !base.is_empty() && origin(&s.target) == base => {
                        let rest = &s.target[base.len()..];
                        if rest.is_empty() { "/".to_string() } else { rest.to_string() }
                    }
                    _ => s.target.clone(),
                };
                SideCommand { command: s.command.clone(), target, value: s.value.clone(), ..Default::default() }
            })
            .collect();
        SideProject {
            name: name.to_string(),
            url: base,
            tests: vec![SideTest { name: name.to_string(), commands, ..Default::default() }],
            ..Default::default()
        }
    }

    pub async fn close(mut self) {
        let _ = self.stop_recording().await;
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.session.close()).await;
        if let Ok(p) = shared_path() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Width and height from a JPEG's frame header.
pub(crate) fn jpeg_size(jpeg: &[u8]) -> Option<(u16, u16)> {
    let mut i = 2;
    while i + 9 < jpeg.len() {
        if jpeg[i] != 0xff {
            return None;
        }
        let marker = jpeg[i + 1];
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        // SOF0..SOF15, except DHT (C4), JPG (C8) and DAC (CC).
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let h = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]);
            let w = u16::from_be_bytes([jpeg[i + 7], jpeg[i + 8]]);
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// On macOS, turn the Motion JPEG movie into an H.264 MP4 that plays and
/// shares anywhere; keep the .mov if that isn't possible.
pub(crate) fn to_mp4(mov: &Path) -> PathBuf {
    if !cfg!(target_os = "macos") {
        return mov.to_path_buf();
    }
    let mp4 = mov.with_extension("mp4");
    let converted = std::process::Command::new("/usr/bin/avconvert")
        .args(["--preset", "PresetHighestQuality", "--replace", "--source"])
        .arg(mov)
        .arg("--output")
        .arg(&mp4)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if converted && mp4.metadata().is_ok_and(|m| m.len() > 0) {
        let _ = std::fs::remove_file(mov);
        mp4
    } else {
        mov.to_path_buf()
    }
}

fn arrow(key: &str) -> i64 {
    match key {
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        _ => 40,
    }
}

/// Only this user may read it: it lets a process drive the browser.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn normalize(url: &str) -> String {
    let url = url.trim();
    if url.contains("://") || url.starts_with("about:") || url.starts_with("data:") {
        url.to_string()
    } else if url.starts_with("localhost") || url.starts_with("127.") {
        format!("http://{url}")
    } else {
        format!("https://{url}")
    }
}

/// `https://host:port` of a URL, or "" when it has none.
fn origin(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{scheme}://{host}")
}

/// The shared browser, driven by everyone watching it (desktop and phone).
pub type Slot = Mutex<Option<Browser>>;

/// Run one action and return the browser's state (with a fresh frame), or
/// `{"open": false}` once closed.
///
/// `args.action`: state; open {url}; go {url}; back; forward; reload; close;
/// mouse {kind: down|up|move, x, y} and wheel {x, y, dx, dy} (x and y are
/// fractions of the viewport, deltas CSS pixels); text {text}; key {key:
/// Enter|Tab|Backspace|Delete|Escape|Arrow*|Home|End|PageUp|PageDown|SelectAll};
/// tap {x, y} and scroll {dy, a fraction of the height} for touch screens;
/// resize {width, height}; clear (forget recorded steps); save {name};
/// screenshot; record_start; record_stop (answers with `captured`);
/// tab_new {url?}; tab_switch {id}; tab_close {id} (the last one closes the
/// browser). The state lists `tabs`: [{id, title, url, active}].
/// `mouse` `down` and `move` answer without a frame, to stay quick (so a click's
/// `mouse up` is never blocked behind a `mouse down` screenshot).
/// `status` answers `{"open", "busy"}` at once, without a frame or waiting:
/// busy while another action holds the browser (for the in-use light).
pub async fn dispatch(slot: &Slot, cfg: &TestConfig, args: &Value) -> Result<Value> {
    let action = args["action"].as_str().unwrap_or("state");
    if action == "status" {
        return Ok(match slot.try_lock() {
            Ok(guard) => json!({"open": guard.is_some(), "busy": false}),
            Err(_) => json!({"open": true, "busy": true}),
        });
    }
    let mut guard = slot.lock().await;
    match action {
        "open" => {
            let url = args["url"].as_str().filter(|u| !u.trim().is_empty()).context("enter a web address")?;
            if let Some(b) = guard.take() {
                b.close().await;
            }
            *guard = Some(Browser::open(cfg, url).await?);
        }
        "close" => {
            if let Some(b) = guard.take() {
                b.close().await;
            }
            return Ok(json!({"open": false}));
        }
        _ => {
            let Some(b) = guard.as_mut() else {
                return match action {
                    "state" => Ok(json!({"open": false})),
                    _ => bail!("the browser isn't open; enter a web address"),
                };
            };
            let (x, y) = (args["x"].as_f64().unwrap_or(0.5), args["y"].as_f64().unwrap_or(0.5));
            match action {
                "state" => {}
                "go" => b.goto(args["url"].as_str().context("missing url")?).await?,
                "mouse" => match args["kind"].as_str() {
                    Some("down") => {
                        b.mouse_down(x, y).await?;
                        return Ok(json!({"open": true, "editable": b.editable}));
                    }
                    Some("up") => b.mouse_up(x, y).await?,
                    _ => {
                        let (px, py) = b.point(x, y).await?;
                        b.mouse("mouseMoved", px, py, json!({"button": "none"})).await?;
                        return Ok(json!({"open": true}));
                    }
                },
                "tap" => {
                    b.mouse_down(x, y).await?;
                    b.mouse_up(x, y).await?;
                }
                "wheel" => {
                    b.wheel(x, y, args["dx"].as_f64().unwrap_or(0.0), args["dy"].as_f64().unwrap_or(0.0)).await?
                }
                "scroll" => {
                    let (_, h) = b.viewport().await?;
                    b.wheel(0.5, 0.5, 0.0, num(args, "dy")?.clamp(-5.0, 5.0) * h).await?
                }
                "text" | "type" => b.text(args["text"].as_str().unwrap_or_default()).await?,
                "key" => b.key(args["key"].as_str().unwrap_or_default()).await?,
                "back" => {
                    b.session.execute("history.back();", vec![]).await?;
                }
                "forward" => {
                    b.session.execute("history.forward();", vec![]).await?;
                }
                "reload" => {
                    b.session.execute("location.reload();", vec![]).await?;
                }
                // A video keeps one size: the page stays as it is until recording stops.
                "resize" if b.recording.is_some() => {}
                "resize" => {
                    // Down to a phone's width, to see a site's small-screen layout.
                    let w = num(args, "width")?.clamp(320.0, 3840.0) as u32;
                    let h = num(args, "height")?.clamp(400.0, 2400.0) as u32;
                    b.set_viewport(w, h).await?;
                }
                "clear" => {
                    b.steps.clear();
                    b.save_recording();
                }
                "screenshot" => {
                    let path = b.screenshot().await?;
                    let mut state = b.state().await?;
                    state["captured"] = json!({"kind": "screenshot", "path": path.to_string_lossy()});
                    return Ok(state);
                }
                "tab_new" => b.new_tab(args["url"].as_str().filter(|u| !u.trim().is_empty())).await?,
                "tab_switch" => b.switch_tab(args["id"].as_str().context("missing tab id")?).await?,
                "tab_close" => {
                    if !b.close_tab(args["id"].as_str().context("missing tab id")?).await? {
                        if let Some(b) = guard.take() {
                            b.close().await;
                        }
                        return Ok(json!({"open": false}));
                    }
                }
                "record_start" => b.start_recording()?,
                "record_stop" => {
                    let path = b.stop_recording().await?;
                    let mut state = b.state().await?;
                    if let Some(path) = path {
                        state["captured"] = json!({"kind": "video", "path": path.to_string_lossy()});
                    }
                    return Ok(state);
                }
                "save" => {
                    let name = args["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("recorded");
                    let dir = config::data_dir()?.join("recordings");
                    std::fs::create_dir_all(&dir)?;
                    let file = dir.join(format!("{}-{}.side", slug(name), chrono::Utc::now().format("%Y%m%d-%H%M%S")));
                    std::fs::write(&file, serde_json::to_vec_pretty(&b.to_side(name))?)?;
                    let mut state = b.state().await?;
                    state["saved"] = json!(file.to_string_lossy());
                    return Ok(state);
                }
                other => bail!("unknown browser action {other:?}"),
            }
        }
    }
    let b = guard.as_mut().context("the browser closed")?;
    let interactive = matches!(action, "tap" | "key" | "text" | "type")
        || (action == "mouse" && args["kind"].as_str() == Some("up"));
    if action == "go" {
        b.watch_new_tab = None;
    }
    if action != "state" {
        tokio::time::sleep(SETTLE).await;
    }
    let watching = b.watch_new_tab.is_some_and(|until| Instant::now() < until);
    let mut switched = false;
    if interactive || (action == "state" && watching) {
        if matches!(b.follow_new_tab().await, Ok(true)) {
            b.watch_new_tab = None;
            switched = true;
        }
    } else if action == "state" {
        b.watch_new_tab = None;
    }
    let state = b.state().await;
    // Start the watch window after `state()` returns so a slow frame capture
    // cannot consume the window before the next `state` poll checks for a tab.
    if interactive && !switched {
        b.watch_new_tab = Some(Instant::now() + NEW_TAB_WINDOW);
    }
    state
}

/// The shared browser of an app that quit without closing it (killed, or
/// crashed): nothing shows it, yet `cs test --shared-browser` would still join
/// it and run unseen. Close it, and stop WebDriver servers whose app is gone.
/// The app calls this as it starts, holding its browser slot.
pub async fn reap_stale() {
    if let Ok(s) = shared()
        && let Ok(session) = Session::attach(&s.webdriver, &s.session)
    {
        let _ = tokio::time::timeout(Duration::from_secs(5), session.close()).await;
    }
    if let Ok(p) = shared_path() {
        let _ = std::fs::remove_file(p);
    }
    driver::stop_orphans().await;
}

fn num(args: &Value, key: &str) -> Result<f64> {
    args[key].as_f64().with_context(|| format!("missing `{key}`"))
}

fn slug(name: &str) -> String {
    let s: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn status_answers_at_once_without_a_browser() {
        let slot: Slot = Mutex::new(None);
        let cfg = TestConfig::default();
        let status = json!({"action": "status"});
        assert_eq!(dispatch(&slot, &cfg, &status).await.unwrap(), json!({"open": false, "busy": false}));
        // Held by another action (a page loading): in use, and still no waiting.
        let _held = slot.lock().await;
        assert_eq!(dispatch(&slot, &cfg, &status).await.unwrap(), json!({"open": true, "busy": true}));
    }

    /// A sign-in form inside a frame from another origin, the way Apple's is: a tap on
    /// its field must offer the keyboard, and typed text must reach that field. Drives a
    /// real Chrome in a throwaway data folder (not the shared browser). Needs Chrome and
    /// tests/commonshell/fixtures/iframe-login served as http://127.0.0.1:4320 and
    /// http://localhost:4321 (see the README there).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn a_tap_in_a_cross_origin_frame_offers_the_keyboard() {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: this test is ignored by default and run on its own.
        unsafe { std::env::set_var("COMMONSHELL_HOME", home.path()) };
        let mut b = Browser::open(&TestConfig::default(), "http://127.0.0.1:4320/outer.html").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let (w, h) = b.viewport().await.unwrap();
        // The email field: frame at (20, 80), field at (10, 40) inside it, 300×40.
        let (fx, fy) = (180.0 / w, 140.0 / h);
        b.mouse_down(fx, fy).await.unwrap();
        b.mouse_up(fx, fy).await.unwrap();
        let editable = b.state().await.unwrap()["editable"].as_bool();
        b.text("me@example.com").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let typed = b.session.execute("return window.__typed;", vec![]).await.unwrap();
        b.close().await;
        assert_eq!(editable, Some(true), "a tap on a field in a cross-origin frame should offer the keyboard");
        assert_eq!(typed.as_str(), Some("me@example.com"), "typed text should reach the framed field");
    }

    #[test]
    fn addresses_get_a_scheme() {
        assert_eq!(normalize("example.com"), "https://example.com");
        assert_eq!(normalize("localhost:3000/a"), "http://localhost:3000/a");
        assert_eq!(normalize(" http://x.test "), "http://x.test");
        assert_eq!(origin("http://127.0.0.1:8765/menu.html?x=1"), "http://127.0.0.1:8765");
        assert_eq!(slug("Sign in & pay!"), "sign-in-pay");
    }

    async fn fake_browser(fake: &super::super::fake_webdriver::FakeWebDriver, tabs: Vec<String>) -> Browser {
        let cfg = TestConfig { webdriver_url: Some(fake.url.clone()), ..Default::default() };
        let drv = driver::start(&cfg).await.unwrap();
        let session = Session::attach(&fake.url, "s1").unwrap();
        Browser {
            session: Arc::new(session),
            _driver: drv,
            steps: Vec::new(),
            editable: false,
            pressed: None,
            recording: None,
            window_frame: None,
            tabs,
            watch_new_tab: None,
            emulated: None,
        }
    }

    #[tokio::test]
    async fn mouse_down_skips_screenshot_and_returns_editable() {
        let fake = super::super::fake_webdriver::FakeWebDriver::start(|method, path, _body| match (method, path) {
            ("POST", "/execute/sync") => Some(json!({"x": 640.0, "y": 400.0, "target": null, "editable": true})),
            ("POST", "/goog/cdp/execute") => Some(json!({})),
            _ => None,
        });
        let slot: Slot = Mutex::new(Some(fake_browser(&fake, vec!["T0".into()]).await));
        let cfg = TestConfig::default();

        let res = dispatch(&slot, &cfg, &json!({"action": "mouse", "kind": "down", "x": 0.5, "y": 0.5}))
            .await
            .unwrap();
        assert_eq!(res, json!({"open": true, "editable": true}));

        let cdp_cmds: Vec<String> = fake
            .bodies("POST", "/goog/cdp/execute")
            .into_iter()
            .filter_map(|b| b["cmd"].as_str().map(String::from))
            .collect();
        assert_eq!(cdp_cmds, vec!["Input.dispatchMouseEvent"]);
    }

    #[tokio::test]
    async fn mouse_up_follows_new_tab_and_brings_it_to_front() {
        use std::sync::Mutex as StdMutex;
        let current = Arc::new(StdMutex::new("T0".to_string()));
        let handles = Arc::new(StdMutex::new(vec!["T0".to_string()]));
        let (cur, hdl) = (current.clone(), handles.clone());
        let fake = super::super::fake_webdriver::FakeWebDriver::start(move |method, path, body| match (method, path) {
            ("POST", "/execute/sync") => {
                if body["script"].as_str().is_some_and(|s| s.contains("innerWidth, innerHeight")) {
                    Some(json!([1280.0, 800.0]))
                } else {
                    Some(json!({"x": 640.0, "y": 400.0, "target": null, "editable": false}))
                }
            }
            ("POST", "/goog/cdp/execute") => match body["cmd"].as_str() {
                Some("Input.dispatchMouseEvent") => {
                    if body["params"]["type"] == "mouseReleased" {
                        let mut h = hdl.lock().unwrap();
                        if !h.iter().any(|x| x == "T1") {
                            h.push("T1".into());
                        }
                    }
                    Some(json!({}))
                }
                Some("Target.getTargets") => Some(json!({"targetInfos": [
                    {"targetId": "T0", "title": "Site one", "url": "http://127.0.0.1/index.html"},
                    // Deliberately empty title to confirm active tab falls back to session.title().
                    {"targetId": "T1", "title": "", "url": "http://127.0.0.1/two.html"}
                ]})),
                Some("Page.captureScreenshot") => Some(json!({"data": "ZmFrZQ=="})),
                _ => Some(json!({})),
            },
            ("GET", "/window/handles") => Some(json!(hdl.lock().unwrap().clone())),
            ("GET", "/window") => Some(json!(cur.lock().unwrap().clone())),
            ("POST", "/window") => {
                *cur.lock().unwrap() = body["handle"].as_str().unwrap_or_default().to_string();
                Some(Value::Null)
            }
            ("GET", "/url") => {
                let c = cur.lock().unwrap().clone();
                Some(json!(if c == "T1" { "http://127.0.0.1/two.html" } else { "http://127.0.0.1/index.html" }))
            }
            ("GET", "/title") => {
                let c = cur.lock().unwrap().clone();
                Some(json!(if c == "T1" { "Site two" } else { "Site one" }))
            }
            _ => None,
        });
        let slot: Slot = Mutex::new(Some(fake_browser(&fake, vec!["T0".into()]).await));
        let cfg = TestConfig::default();

        let res = dispatch(&slot, &cfg, &json!({"action": "mouse", "kind": "up", "x": 0.5, "y": 0.5}))
            .await
            .unwrap();
        assert_eq!(res["title"], "Site two");
        assert_eq!(res["tabs"][1]["id"], "T1");
        assert_eq!(res["tabs"][1]["active"], true);
        assert_eq!(res["tabs"][1]["title"], "Site two");

        let cdp_cmds: Vec<String> = fake
            .bodies("POST", "/goog/cdp/execute")
            .into_iter()
            .filter_map(|b| b["cmd"].as_str().map(String::from))
            .collect();
        let bring = cdp_cmds.iter().position(|c| c == "Page.bringToFront").expect("Page.bringToFront sent");
        let shot = cdp_cmds.iter().position(|c| c == "Page.captureScreenshot").expect("screenshot sent");
        assert!(bring < shot, "tab must be brought to front before capturing screenshot: {cdp_cmds:?}");
    }

    #[tokio::test]
    async fn delayed_new_tab_is_followed_on_state_poll_and_screenshot_errors_keep_tabs() {
        use std::sync::Mutex as StdMutex;
        let current = Arc::new(StdMutex::new("T0".to_string()));
        let handles = Arc::new(StdMutex::new(vec!["T0".to_string()]));
        let (cur, hdl) = (current.clone(), handles.clone());
        let fake = super::super::fake_webdriver::FakeWebDriver::start(move |method, path, body| match (method, path) {
            ("POST", "/execute/sync") => {
                if body["script"].as_str().is_some_and(|s| s.contains("innerWidth, innerHeight")) {
                    Some(json!([1280.0, 800.0]))
                } else {
                    Some(json!({"x": 640.0, "y": 400.0, "target": null, "editable": false}))
                }
            }
            ("POST", "/goog/cdp/execute") => match body["cmd"].as_str() {
                Some("Target.getTargets") => Some(json!({"targetInfos": [
                    {"targetId": "T0", "title": "Site one", "url": "http://127.0.0.1/index.html"},
                    {"targetId": "T1", "title": "Site two", "url": "http://127.0.0.1/two.html"}
                ]})),
                // Simulate a transient screenshot error while the new tab is loading.
                Some("Page.captureScreenshot") => Some(json!({"error": "unknown error", "message": "frame unavailable"})),
                _ => Some(json!({})),
            },
            ("GET", "/window/handles") => Some(json!(hdl.lock().unwrap().clone())),
            ("GET", "/window") => Some(json!(cur.lock().unwrap().clone())),
            ("POST", "/window") => {
                *cur.lock().unwrap() = body["handle"].as_str().unwrap_or_default().to_string();
                Some(Value::Null)
            }
            ("GET", "/url") => {
                let c = cur.lock().unwrap().clone();
                Some(json!(if c == "T1" { "http://127.0.0.1/two.html" } else { "http://127.0.0.1/index.html" }))
            }
            ("GET", "/title") => {
                let c = cur.lock().unwrap().clone();
                Some(json!(if c == "T1" { "Site two" } else { "Site one" }))
            }
            _ => None,
        });
        let slot: Slot = Mutex::new(Some(fake_browser(&fake, vec!["T0".into()]).await));
        let cfg = TestConfig::default();

        // Tab hasn't opened yet when mouse_up settles.
        let r1 = dispatch(&slot, &cfg, &json!({"action": "mouse", "kind": "up", "x": 0.5, "y": 0.5}))
            .await
            .unwrap();
        assert_eq!(r1["tabs"].as_array().unwrap().len(), 1);
        assert!(r1.get("frame").is_none());

        // Chrome spawns the new tab later; the next state poll switches to it and returns tabs even without a frame.
        handles.lock().unwrap().push("T1".into());
        let r2 = dispatch(&slot, &cfg, &json!({"action": "state"})).await.unwrap();
        assert_eq!(r2["tabs"][1]["id"], "T1");
        assert_eq!(r2["tabs"][1]["active"], true);
        assert_eq!(r2["tabs"][1]["title"], "Site two");
        assert!(r2.get("frame").is_none());
    }
}
