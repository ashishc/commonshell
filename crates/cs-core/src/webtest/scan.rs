//! Read the screen as text, like a document scanner, instead of a screenshot
//! (`cs page`, MCP `page_snapshot` and `page_find`). Each heading, notice,
//! element one can act on and (when asked) text block becomes one short line,
//! in reading order; elements end with a locator that finds only them, so the
//! line can go straight into a step:
//!
//! ```text
//! input:email "Email" (required) → id=email
//! checkbox "Remember me" [ ] → id=remember
//! button "Sign in" → xpath=//button[normalize-space()='Sign in']
//! ```
//!
//! It reads the Commonshell microbrowser's page (from the page's DOM) or an
//! Android app's screen (from Appium's element tree), the same way for both.
//! `find` ranks the lines for a query; `changes` gives only the lines added and
//! removed since the last read of the same screen.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Live;
use super::webdriver::Session;
use crate::config::{self, TestConfig};

/// How to read the screen.
#[derive(Debug, Clone)]
pub enum Scan<'a> {
    /// Everything on it (or under `within`).
    Snapshot,
    /// Only the lines added or removed since the last read of this screen.
    Changes,
    /// The lines that best match the query, best first.
    Find(&'a str),
}

/// Which screen to read.
#[derive(Debug, Clone)]
pub enum ScanTarget {
    /// The page open in the Commonshell microbrowser.
    Microbrowser,
    /// The Android device's screen, through Appium at this URL.
    Android { appium: String },
}

/// What to read, besides the mode and target.
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Only under this CSS selector (pages only).
    pub within: Option<String>,
    /// Most elements (snapshot) or matches (find).
    pub max: usize,
    /// Also text blocks (always on for a phone screen).
    pub text: bool,
    /// Only what is on screen now (a phone screen always is).
    pub viewport: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Head,
    Note,
    El,
    Text,
}

/// One thing on the screen.
#[derive(Debug, Clone, Deserialize)]
struct Item {
    k: Kind,
    /// What it is and says, without the locator: `button "Sign in"`.
    line: String,
    /// A locator that finds only it.
    loc: String,
    /// Its label or text, what a query is mostly matched against.
    text: String,
    /// Its id, name, placeholder, type, class ... also matched, less strongly.
    #[serde(default)]
    attrs: String,
    /// The heading (or title text) it is under.
    #[serde(default)]
    near: String,
}

impl Item {
    fn located(&self) -> String {
        format!("{} → {}", self.line, self.loc)
    }
}

/// Read the screen. See the module docs.
pub async fn page_scan(
    scan: Scan<'_>,
    target: &ScanTarget,
    opts: &ScanOptions,
    cfg: &TestConfig,
    live: Option<&Live>,
) -> Result<Value> {
    let want_text = opts.text || matches!(scan, Scan::Find(_));
    let (items, mut out, screen) = match target {
        ScanTarget::Microbrowser => {
            let wd = super::exec::session(None, live).await?;
            web_items(&wd, opts, want_text).await?
        }
        ScanTarget::Android { appium } => android_screen(appium, cfg).await?,
    };
    let key = format!("{screen}|{}|{}|{}", opts.within.as_deref().unwrap_or(""), opts.text, opts.viewport);
    let rendered = render(&items, &scan, opts, &key, &last_path()?);
    if let (Some(o), Value::Object(r)) = (out.as_object_mut(), rendered) {
        o.extend(r);
    }
    Ok(out)
}

/// The page's elements that best match `query`, best first, each a line with a
/// locator that finds only it (as `page_find` gives them).
pub(crate) async fn closest(wd: &Session, query: &str, max: usize) -> Result<Vec<String>> {
    let opts = ScanOptions { max, text: true, ..Default::default() };
    let (items, _, _) = web_items(wd, &opts, true).await?;
    let found = render(&items, &Scan::Find(query), &opts, "", std::path::Path::new(""));
    Ok(found["matches"].as_array().map(|m| m.iter().filter_map(|l| l.as_str().map(String::from)).collect()).unwrap_or_default())
}

/// Words to look for when a locator found nothing: what it names, without the
/// locator's syntax. `id=signInBtn` → "sign in btn"; `xpath=//button[normalize-space()='Log in']` → "button log in".
pub(crate) fn words_of(target: &str) -> String {
    const NOISE: &[&str] = &["id", "name", "css", "xpath", "linktext", "partiallinktext", "link", "normalize", "space",
        "contains", "text", "nth", "of", "type", "child", "div", "span", "and", "or", "not", "starts", "with", "class", "aria", "data"];
    let mut spaced = String::new();
    let mut prev_lower = false;
    for c in target.chars() {
        if c.is_uppercase() && prev_lower {
            spaced.push(' ');
        }
        prev_lower = c.is_lowercase();
        spaced.push(if c.is_alphanumeric() { c } else { ' ' });
    }
    spaced
        .to_lowercase()
        .split_whitespace()
        .filter(|w| !NOISE.contains(w) && !w.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Lay the items out as the mode asks.
fn render(items: &[Item], scan: &Scan<'_>, opts: &ScanOptions, key: &str, last: &std::path::Path) -> Value {
    let max = opts.max.max(1);
    if let Scan::Find(q) = scan {
        let mut scored: Vec<(f32, &Item)> = items.iter().filter_map(|it| score(it, q).map(|s| (s, it))).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let matches: Vec<String> = scored
            .iter()
            .take(max)
            .map(|(_, it)| match it.near.is_empty() || it.k == Kind::Head {
                true => it.located(),
                false => format!("{}  (under \"{}\")", it.located(), it.near),
            })
            .collect();
        let more = scored.len().saturating_sub(max);
        let mut v = json!({"matches": matches});
        if more > 0 {
            v["more"] = more.into();
        }
        return v;
    }
    let (mut lines, mut els, mut more, mut chars) = (vec![], 0, 0, 0);
    for it in items {
        match it.k {
            Kind::El => {
                els += 1;
                if els > max {
                    more += 1;
                    continue;
                }
                lines.push(it.located());
            }
            Kind::Note => lines.push(it.located()),
            Kind::Head => lines.push(it.line.clone()),
            Kind::Text => {
                chars += it.line.len();
                if chars <= 6000 {
                    lines.push(it.line.clone());
                }
            }
        }
    }
    let prev = remember(last, key, &lines);
    let mut v = match (scan, prev) {
        (Scan::Changes, Some(prev)) => {
            let added: Vec<&String> = lines.iter().filter(|l| !prev.contains(l)).collect();
            let removed: Vec<&String> = prev.iter().filter(|l| !lines.contains(l)).collect();
            let unchanged = lines.len() - added.len();
            json!({"added": added, "removed": removed, "unchanged": unchanged})
        }
        (Scan::Changes, None) => json!({"new_screen": true, "lines": lines}),
        _ => json!({"lines": lines}),
    };
    if more > 0 {
        v["more"] = more.into();
    }
    v
}

/// How well an item matches a query, or None when no word of it does.
fn score(it: &Item, query: &str) -> Option<f32> {
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return None;
    }
    let main = it.text.to_lowercase();
    let main_words: Vec<&str> = main.split(|c: char| !c.is_alphanumeric()).collect();
    let attrs = format!("{} {}", it.attrs, it.line).to_lowercase();
    let near = it.near.to_lowercase();
    let (mut score, mut hit) = (0.0, 0);
    for w in &words {
        if main_words.contains(w) {
            score += 3.0;
            hit += 1;
        } else if main.contains(w) {
            score += 2.0;
            hit += 1;
        } else if attrs.contains(w) {
            score += 1.0;
            hit += 1;
        } else if near.contains(w) {
            score += 0.5;
        }
    }
    if hit == 0 {
        return None;
    }
    if hit == words.len() {
        score += 2.0;
    }
    if main == q {
        score += 5.0;
    }
    if it.k == Kind::El {
        score += 0.5;
    }
    Some(score)
}

/// The last lines read of each screen, kept between calls for `changes`.
fn last_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("scan-last.json"))
}

/// Keep `lines` as the last read of `key` (in `path`) and return the read before it.
fn remember(path: &std::path::Path, key: &str, lines: &[String]) -> Option<Vec<String>> {
    if key.is_empty() {
        return None; // a lookup (`closest`), not a read to compare with later
    }
    let mut all: HashMap<String, Vec<String>> =
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let prev = all.insert(key.to_string(), lines.to_vec());
    if all.len() > 50 {
        all.retain(|k, _| k == key);
    }
    let _ = std::fs::write(path, serde_json::to_vec(&all).unwrap_or_default());
    prev
}

// ---------------------------------------------------------------- pages

/// Lists the page's items in reading order (see [`Item`]).
const WEB_ITEMS: &str = r##"
const [within, withText, viewOnly] = arguments;
const root = within ? document.querySelector(within) : document.body;
if (!root) return { error: 'nothing matches ' + within };
const ACT = 'a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=checkbox],' +
  '[role=radio],[role=tab],[role=menuitem],[role=option],[role=switch],[role=combobox],[contenteditable=""],[contenteditable=true],[onclick]';
const HEAD = 'h1,h2,h3,h4,h5,h6,[role=heading]';
const NOTE = '[role=alert],[role=status],[aria-live=assertive],[aria-live=polite],dialog[open],[role=dialog],[role=alertdialog]';
const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE']);
const clean = (t, n = 80) => (t || '').replace(/\s+/g, ' ').trim().slice(0, n);
const shown = (e) => { const r = e.getBoundingClientRect(); if (r.width <= 0 || r.height <= 0) return false;
  if (viewOnly && (r.bottom < 0 || r.top > innerHeight || r.right < 0 || r.left > innerWidth)) return false;
  const s = getComputedStyle(e); return s.visibility !== 'hidden' && s.display !== 'none'; };
const FIELD = ['INPUT', 'SELECT', 'TEXTAREA'];
const label = (e) => clean((e.labels && e.labels[0] && e.labels[0].innerText) || e.getAttribute('aria-label')
  || e.getAttribute('placeholder') || (FIELD.includes(e.tagName) ? '' : e.innerText)
  || e.getAttribute('title') || e.getAttribute('alt') || (['submit', 'button', 'reset'].includes(e.type) ? e.value : '')
  || (e.querySelector && e.querySelector('img[alt]') ? e.querySelector('img[alt]').alt : '')
  || (FIELD.includes(e.tagName) ? e.getAttribute('name') || e.id : ''));
const kind = (e) => { const t = e.tagName.toLowerCase(); const role = e.getAttribute('role');
  if (t === 'input') { const ty = e.type || 'text';
    return ['checkbox', 'radio', 'submit', 'button', 'reset', 'file', 'range', 'color'].includes(ty) ? ty : 'input:' + ty; }
  if (role && !['button', 'select', 'textarea'].includes(t)) return role;
  return t === 'a' ? 'link' : t; };
const elLine = (e) => { let s = kind(e); const l = label(e); if (l) s += ' "' + l + '"';
  if (e.tagName === 'SELECT') { const o = e.options[e.selectedIndex];
    s += ' = "' + clean(o && o.text, 40) + '" {' + [...e.options].slice(0, 12).map((x) => clean(x.text, 30)).join('|') + (e.options.length > 12 ? '|…' : '') + '}'; }
  else if (['INPUT', 'TEXTAREA'].includes(e.tagName) && !['checkbox', 'radio', 'submit', 'button', 'reset', 'file'].includes(e.type) && e.value)
    s += e.type === 'password' ? ' = (set)' : ' = "' + clean(e.value, 40) + '"';
  const ac = e.getAttribute('aria-checked') || e.getAttribute('aria-selected');
  if (e.type === 'checkbox' || e.type === 'radio') s += e.checked ? ' [x]' : ' [ ]'; else if (ac) s += ac === 'true' ? ' [x]' : ' [ ]';
  if (e.disabled || e.getAttribute('aria-disabled') === 'true') s += ' (disabled)';
  if (e.required) s += ' (required)';
  if (e.getAttribute('aria-invalid') === 'true') s += ' (invalid)';
  return s; };
const attrs = (e) => [e.id, e.getAttribute('name'), e.getAttribute('placeholder'), e.getAttribute('aria-label'), e.getAttribute('title'),
  e.getAttribute('data-testid'), e.getAttribute('href'), e.type, e.getAttribute('role'), e.tagName].filter(Boolean).join(' ');
const items = []; const covered = new Set(); let near = '';
const under = (e) => { for (let c = e.parentElement; c && c !== root.parentElement; c = c.parentElement) if (covered.has(c)) return true; return false; };
const add = (k, e, text, line) => items.push({ k, loc: window.__csLocate(e), text, line, attrs: attrs(e), near });
let seen = 0;
for (const e of [root, ...root.querySelectorAll('*')]) {
  if (++seen > 10000 || items.length > 3000) break;
  if (SKIP.has(e.tagName) || e.closest('svg')) continue;
  if (e.matches(HEAD)) { if (!shown(e)) continue; const t = clean(e.innerText, 60);
    if (t) { near = ''; add('head', e, t, 'h' + (e.getAttribute('aria-level') || (e.tagName[0] === 'H' ? e.tagName[1] : '2')) + ' ' + t); near = t; }
    covered.add(e); continue; }
  if (e.matches(NOTE)) { if (!shown(e)) continue; const t = clean(e.innerText, 160);
    if (t) add('note', e, t, (e.getAttribute('role') || 'dialog') + ': "' + t + '"'); covered.add(e); continue; }
  if (e.matches(ACT)) { if (!shown(e)) continue; add('el', e, label(e), elLine(e)); covered.add(e); continue; }
  if (!withText || under(e)) continue;
  if (![...e.childNodes].some((c) => c.nodeType === 3 && c.textContent.trim().length > 1) || !shown(e)) continue;
  const t = clean(e.innerText, 160); if (!t) continue;
  add('text', e, t, '"' + t + '"'); covered.add(e);
}
return { items };
"##;

async fn web_items(wd: &Session, opts: &ScanOptions, want_text: bool) -> Result<(Vec<Item>, Value, String)> {
    wd.execute(super::browse::LOCATOR, vec![]).await?;
    let v = wd
        .execute(WEB_ITEMS, vec![opts.within.as_deref().into(), want_text.into(), opts.viewport.into()])
        .await?;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        bail!("{e}");
    }
    let items: Vec<Item> = serde_json::from_value(v["items"].clone()).context("reading the page's items")?;
    let url = wd.current_url().await.unwrap_or_default();
    let out = json!({"url": url, "title": wd.title().await.unwrap_or_default()});
    Ok((items, out, url))
}

// ---------------------------------------------------------------- Android

/// The phone session `cs page --target android` reads through, kept between calls.
#[derive(Debug, Serialize, Deserialize)]
struct PhoneSession {
    appium: String,
    session: String,
}

fn phone_path() -> Result<PathBuf> {
    Ok(config::data_dir()?.join("phone.json"))
}

/// An Appium session on the Android device: the one used last, else one that
/// is open (a running test, Appium Inspector), else a new one that attaches to
/// whatever is on screen (no app is started or reset).
async fn phone_session(appium: &str, cfg: &TestConfig) -> Result<Session> {
    let appium = appium.trim_end_matches('/');
    let path = phone_path()?;
    let saved: Option<PhoneSession> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    if let Some(s) = saved.filter(|s| s.appium == appium) {
        let wd = Session::attach(appium, &s.session)?;
        if wd.source().await.is_ok() {
            return Ok(wd);
        }
    }
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build()?;
    http.get(format!("{appium}/status"))
        .send()
        .await
        .with_context(|| format!("Appium isn't answering at {appium}: start it (see the cs-appium-testing skill) or pass --appium"))?;
    for list in ["/appium/sessions", "/sessions"] {
        let Ok(resp) = http.get(format!("{appium}{list}")).send().await else { continue };
        let Ok(v) = resp.json::<Value>().await else { continue };
        let open = v["value"].as_array().into_iter().flatten().find(|s| {
            let caps = &s["capabilities"];
            caps["platformName"].as_str().is_some_and(|p| p.eq_ignore_ascii_case("android"))
        });
        if let Some(id) = open.and_then(|s| s["id"].as_str()) {
            let wd = Session::attach(appium, id)?;
            save_phone(appium, id);
            return Ok(wd);
        }
    }
    let mut caps = json!({
        "platformName": "Android",
        "appium:automationName": "UiAutomator2",
        "appium:noReset": true,
        "appium:newCommandTimeout": 1800,
    });
    if let (Some(c), Some(extra)) = (caps.as_object_mut(), cfg.capabilities.as_ref().and_then(Value::as_object)) {
        for (k, v) in extra.iter().filter(|(k, _)| k.starts_with("appium:") && !matches!(k.as_str(), "appium:app" | "appium:appPackage" | "appium:appActivity")) {
            c.insert(k.clone(), v.clone());
        }
    }
    let wd = Session::new(appium, caps).await.context("starting an Appium session on the Android device")?;
    save_phone(appium, &wd.id);
    Ok(wd)
}

fn save_phone(appium: &str, session: &str) {
    if let Ok(p) = phone_path() {
        let s = PhoneSession { appium: appium.into(), session: session.into() };
        let _ = std::fs::write(p, serde_json::to_vec_pretty(&s).unwrap_or_default());
    }
}

async fn android_screen(appium: &str, cfg: &TestConfig) -> Result<(Vec<Item>, Value, String)> {
    let wd = phone_session(appium, cfg).await?;
    let xml = wd.source().await?;
    let items = android_items(&xml)?;
    let app = wd.appium_get("/appium/device/current_package").await.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    let screen = wd.appium_get("/appium/device/current_activity").await.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    let out = json!({"app": app, "screen": screen});
    Ok((items, out, format!("android:{app}{screen}")))
}

/// One node of a UiAutomator2 element tree.
#[derive(Debug, Default, Clone)]
struct Node {
    class: String,
    text: String,
    desc: String,
    rid: String,
    hint: String,
    clickable: bool,
    checkable: bool,
    checked: bool,
    enabled: bool,
    password: bool,
    scrollable: bool,
    selected: bool,
    displayed: bool,
    depth: usize,
}

fn parse_nodes(xml: &str) -> Result<Vec<Node>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let (mut nodes, mut depth) = (vec![], 0usize);
    loop {
        let (e, empty) = match reader.read_event().context("reading the screen's element tree")? {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let tag = e.name().as_ref().to_string();
        if tag != "hierarchy" {
            let mut n = Node { class: tag, enabled: true, displayed: true, depth, ..Default::default() };
            for a in e.attributes().flatten() {
                let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_default();
                let yes = v == "true";
                match a.key.as_ref() {
                    "class" => n.class = v,
                    "text" => n.text = v,
                    "content-desc" => n.desc = v,
                    "resource-id" => n.rid = v,
                    "hint" => n.hint = v,
                    "clickable" | "long-clickable" => n.clickable |= yes,
                    "checkable" => n.checkable = yes,
                    "checked" => n.checked = yes,
                    "enabled" => n.enabled = yes,
                    "password" => n.password = yes,
                    "scrollable" => n.scrollable = yes,
                    "selected" => n.selected = yes,
                    "displayed" => n.displayed = yes,
                    _ => {}
                }
            }
            nodes.push(n);
        }
        if !empty {
            depth += 1;
        }
    }
    Ok(nodes)
}

fn short(class: &str) -> &str {
    class.rsplit('.').next().unwrap_or(class)
}

fn android_kind(n: &Node) -> &'static str {
    match short(&n.class) {
        "EditText" | "AutoCompleteTextView" | "MultiAutoCompleteTextView" | "TextInputEditText" | "SearchAutoComplete" => "input",
        "Button" | "ImageButton" | "MaterialButton" | "FloatingActionButton" | "ExtendedFloatingActionButton" | "AppCompatButton" => "button",
        "CheckBox" | "CheckedTextView" | "MaterialCheckBox" | "AppCompatCheckBox" => "checkbox",
        "Switch" | "SwitchCompat" | "SwitchMaterial" | "MaterialSwitch" | "ToggleButton" => "switch",
        "RadioButton" | "MaterialRadioButton" | "AppCompatRadioButton" => "radio",
        "Spinner" | "AppCompatSpinner" => "select",
        "SeekBar" | "RatingBar" | "Slider" => "slider",
        "TextView" | "AppCompatTextView" | "MaterialTextView" => "link",
        "ImageView" | "AppCompatImageView" => "image",
        "Toast" => "toast",
        c if c.contains("Tab") => "tab",
        _ if n.checkable => "checkbox",
        _ => "item",
    }
}

fn clip(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// A short, unique locator for node `i`, as the runner reads native locators.
/// A row without its own id, description or text is found by a unique text
/// inside it (a tap lands in the middle of that text, so on the row).
fn android_locator(nodes: &[Node], i: usize) -> String {
    android_locator_in(nodes, i, i + 1..i + 1)
}

fn android_locator_in(nodes: &[Node], i: usize, inner: std::ops::Range<usize>) -> String {
    let n = &nodes[i];
    let count = |f: &dyn Fn(&Node) -> bool| nodes.iter().filter(|m| f(m)).count();
    if !n.rid.is_empty() && count(&|m| m.rid == n.rid) == 1 {
        return format!("id={}", n.rid);
    }
    if !n.desc.is_empty() && count(&|m| m.desc == n.desc) == 1 {
        return format!("accessibility id={}", n.desc);
    }
    let quote = |s: &str| if s.contains('\'') { (!s.contains('"')).then(|| format!("\"{s}\"")) } else { Some(format!("'{s}'")) };
    if !n.text.is_empty() && !n.password && count(&|m| m.text == n.text) == 1
        && let Some(q) = quote(&n.text)
    {
        return format!("xpath=//*[@text={q}]");
    }
    for j in inner {
        let m = &nodes[j];
        if m.displayed && !m.text.is_empty() && !m.password && count(&|o| o.text == m.text) == 1
            && let Some(q) = quote(&m.text)
        {
            return format!("xpath=//*[@text={q}]");
        }
    }
    let nth = nodes[..=i].iter().filter(|m| m.class == n.class).count();
    format!("xpath=(//{})[{nth}]", n.class)
}

/// The items of an Android screen, from Appium's page source (UiAutomator2).
/// A tappable row is one line, labelled with the texts inside it and showing
/// the state of a switch or checkbox in it.
fn android_items(xml: &str) -> Result<Vec<Item>> {
    let nodes = parse_nodes(xml)?;
    // The nodes in a subtree follow their root, deeper than it.
    let end_of = |i: usize| (i + 1..nodes.len()).find(|&j| nodes[j].depth <= nodes[i].depth).unwrap_or(nodes.len());
    let (mut items, mut near, mut skip_to) = (vec![], String::new(), 0);
    let mut hidden_to = 0;
    for i in 0..nodes.len() {
        let n = &nodes[i];
        if i < hidden_to {
            continue;
        }
        if !n.displayed {
            hidden_to = end_of(i);
            continue;
        }
        let kind = android_kind(n);
        let el = n.clickable || n.checkable || matches!(kind, "input" | "button" | "checkbox" | "switch" | "radio" | "select" | "slider");
        let attrs = format!("{} {} {}", n.rid.rsplit('/').next().unwrap_or(""), n.desc, short(&n.class));
        if i < skip_to {
            continue;
        }
        if kind == "toast" && !n.text.is_empty() {
            let t = clip(&n.text, 160);
            items.push(Item { k: Kind::Note, line: format!("toast: \"{t}\""), loc: android_locator(&nodes, i), text: t, attrs, near: near.clone() });
            continue;
        }
        if el {
            let end = end_of(i);
            let inner = &nodes[i + 1..end];
            let label = match kind {
                "input" => [&n.hint, &n.desc].into_iter().find(|s| !s.is_empty()).cloned()
                    .unwrap_or_else(|| n.rid.rsplit('/').next().unwrap_or("").to_string()),
                _ => {
                    let own = [&n.text, &n.desc].into_iter().find(|s| !s.is_empty()).cloned();
                    own.unwrap_or_else(|| {
                        let texts: Vec<&str> = inner.iter().filter(|m| m.displayed).flat_map(|m| [m.text.as_str(), m.desc.as_str()])
                            .filter(|s| !s.is_empty()).take(2).collect();
                        texts.join(" · ")
                    })
                }
            };
            let label = clip(&label, 80);
            let mut line = if label.is_empty() { kind.to_string() } else { format!("{kind} \"{label}\"") };
            if kind == "input" && !n.text.is_empty() && n.text != n.hint {
                line += &if n.password { " = (set)".to_string() } else { format!(" = \"{}\"", clip(&n.text, 40)) };
            }
            if kind == "select" && let Some(v) = inner.iter().find(|m| !m.text.is_empty()) {
                line += &format!(" = \"{}\"", clip(&v.text, 40));
            }
            let check = if n.checkable { Some(n.checked) } else { inner.iter().find(|m| m.checkable).map(|m| m.checked) };
            if let Some(c) = check {
                line += if c { " [x]" } else { " [ ]" };
            }
            if n.selected && kind != "input" {
                line += " (selected)";
            }
            if !n.enabled {
                line += " (disabled)";
            }
            items.push(Item { k: Kind::El, line, loc: android_locator_in(&nodes, i, i + 1..end), text: label, attrs, near: near.clone() });
            skip_to = end;
            continue;
        }
        if n.scrollable {
            let line = format!("scrollable {}", short(&n.class));
            items.push(Item { k: Kind::El, line, loc: android_locator(&nodes, i), text: String::new(), attrs, near: near.clone() });
            continue;
        }
        if !n.text.is_empty() {
            let t = clip(&n.text, 160);
            items.push(Item { k: Kind::Text, line: format!("\"{t}\""), loc: android_locator(&nodes, i), text: t.clone(), attrs, near: near.clone() });
            near = clip(&t, 60);
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy index="0" class="hierarchy" rotation="0" width="1080" height="2400">
  <android.widget.FrameLayout index="0" class="android.widget.FrameLayout" text="" resource-id="" clickable="false" displayed="true">
    <android.widget.TextView index="0" class="android.widget.TextView" text="Network &amp; internet" resource-id="com.android.settings:id/title" displayed="true" />
    <android.widget.LinearLayout index="1" class="android.widget.LinearLayout" text="" clickable="true" enabled="true" displayed="true">
      <android.widget.TextView index="0" class="android.widget.TextView" text="Wi‑Fi" resource-id="android:id/title" displayed="true" />
      <android.widget.TextView index="1" class="android.widget.TextView" text="Off" resource-id="android:id/summary" displayed="true" />
      <android.widget.Switch index="2" class="android.widget.Switch" text="" resource-id="android:id/switch_widget" checkable="true" checked="false" clickable="false" displayed="true" />
    </android.widget.LinearLayout>
    <android.widget.EditText index="2" class="android.widget.EditText" text="sam@x.test" hint="Email" resource-id="com.app:id/email" clickable="true" displayed="true" />
    <android.widget.EditText index="3" class="android.widget.EditText" text="••••" resource-id="com.app:id/pin" password="true" clickable="true" displayed="true" />
    <android.widget.Button index="4" class="android.widget.Button" text="Sign in" clickable="true" enabled="false" displayed="true" />
    <android.widget.Button index="5" class="android.widget.Button" text="Hidden" clickable="true" displayed="false" />
    <android.widget.ImageButton index="6" class="android.widget.ImageButton" content-desc="Navigate up" clickable="true" displayed="true" />
    <android.widget.Toast index="7" class="android.widget.Toast" text="Saved" displayed="true" />
  </android.widget.FrameLayout>
</hierarchy>"#;

    fn lines(items: &[Item]) -> Vec<String> {
        items.iter().map(|it| if it.k == Kind::Text { it.line.clone() } else { it.located() }).collect()
    }

    #[test]
    fn an_android_screen_reads_as_lines() {
        let items = android_items(SETTINGS).unwrap();
        assert_eq!(
            lines(&items),
            vec![
                "\"Network & internet\"",
                "item \"Wi‑Fi · Off\" [ ] → xpath=//*[@text='Wi‑Fi']",
                "input \"Email\" = \"sam@x.test\" → id=com.app:id/email",
                "input \"pin\" = (set) → id=com.app:id/pin",
                "button \"Sign in\" (disabled) → xpath=//*[@text='Sign in']",
                "button \"Navigate up\" → accessibility id=Navigate up",
                "toast: \"Saved\" → xpath=//*[@text='Saved']",
            ]
        );
        assert_eq!(items[1].near, "Network & internet");
    }

    #[test]
    fn a_missed_locator_becomes_words_to_look_for() {
        assert_eq!(words_of("id=signInBtn"), "sign in btn");
        assert_eq!(words_of("xpath=//button[normalize-space()='Log in']"), "button log in");
        assert_eq!(words_of("css=#cart > div:nth-of-type(2) .remove-item"), "cart remove item");
        assert_eq!(words_of("linkText=Forgot password?"), "forgot password");
    }

    #[test]
    fn find_puts_the_best_match_first() {
        let last = std::env::temp_dir().join("unused-scan-last.json");
        let items = android_items(SETTINGS).unwrap();
        let opts = ScanOptions { max: 2, ..Default::default() };
        let v = render(&items, &Scan::Find("wifi"), &opts, "k", &last);
        assert!(v["matches"].as_array().is_none_or(|m| m.is_empty()), "wifi is not a word on screen: {v}");
        let v = render(&items, &Scan::Find("sign in"), &opts, "k", &last);
        assert!(v["matches"][0].as_str().unwrap().starts_with("button \"Sign in\""), "{v}");
        let v = render(&items, &Scan::Find("email"), &opts, "k", &last);
        assert!(v["matches"][0].as_str().unwrap().contains("id=com.app:id/email"), "{v}");
        let v = render(&items, &Scan::Find("up"), &opts, "k", &last);
        assert!(v["matches"][0].as_str().unwrap().contains("Navigate up  (under"), "{v}");
    }

    #[test]
    fn changes_compare_with_the_last_read_of_the_same_screen() {
        let home = tempfile::tempdir().unwrap();
        let last = home.path().join("scan-last.json");
        let item = |line: &str| Item { k: Kind::El, line: line.into(), loc: "id=x".into(), text: String::new(), attrs: String::new(), near: String::new() };
        let opts = ScanOptions { max: 10, ..Default::default() };
        let first = render(&[item("button \"Pay\"")], &Scan::Changes, &opts, "screen-a", &last);
        assert_eq!(first["new_screen"], true);
        let next = render(&[item("button \"Paid\""), item("alert")], &Scan::Changes, &opts, "screen-a", &last);
        assert_eq!(next["added"].as_array().unwrap().len(), 2);
        assert_eq!(next["removed"][0], "button \"Pay\" → id=x");
        let other = render(&[item("x")], &Scan::Changes, &opts, "screen-b", &last);
        assert_eq!(other["new_screen"], true);
    }
}
