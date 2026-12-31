// Commonshell Browser Link: service worker. See PROTOCOL.md.
//
// 1. The worker shows a connection code (popup). It holds this browser's key
//    and a secret token; the code is the address plus the token.
// 2. Whoever has the code (an AI agent's MCP server, `cs test --target
//    remote`) connects over an end-to-end encrypted peer-to-peer link
//    (crates/cs-web as wasm in pkg/: iroh, QUIC + TLS 1.3; relays only see
//    ciphertext) and says hello with the token.
// 3. A connected agent says who and where it is (whoami): the popup shows it
//    as on this computer or on another one.
// 4. A run starts with test_start: no Allow page (the code is the key). The
//    worker attaches chrome.debugger to a new tab (or the active one, if asked)
//    and runs the agent's calls (test_call) there, with full access to that tab.

import init, { CsDevice } from "./pkg/cs_web.js";
import { checkNonce, checkRunName, checkFrom, checkHereUrl, checkMachine, checkIps, checkRelayUrl } from "./policy.js";
import { BINDING, RECORDER, RECORDER_OFF, RECORDER_ON, addStep } from "./recorder.js";

const KEEPALIVE_MS = 20_000;

const agents = new Set(); // connected agents
const where = new WeakMap(); // agent -> {machine, here, ips}: here = on this computer (checked); ips as it reports them
const ids = new WeakMap(); // agent -> a number for the popup (Remove)
let nextId = 1;
const refused = new WeakSet(); // removed in the popup: no more requests

// Removed clients stay out until New: by their key, and by the client and
// computer they name (a client makes a new key when it reconnects).
async function removedList() {
  const { removed, token } = await chrome.storage.local.get(["removed", "token"]);
  return removed?.token === token ? removed : { token, peers: [], who: [] };
}
const whoKey = (client, machine) => `${client}\n${machine}`;
const ended = new Map(); // nonce -> why the run ended
let run = null; // {agent, nonce, runName, from, tab, side}: the one active run
// What the person recorded in the run's tab (popup Record): {on, url, steps, script}.
let lastSide = null; // the last test's steps, still shown after its run ends
let rec = { on: false, url: "", steps: [], script: null };
let link = { state: "starting", code: null, error: null };

// The person's settings (popup): {showRuns, shareUsage}. Agents always have
// full access to their tab: any DevTools command, any page.
const DEFAULTS = { showRuns: true, shareUsage: false };
let settings = { ...DEFAULTS };
const loaded = chrome.storage.local.get("settings").then(({ settings: s }) => { if (s) settings = { showRuns: s.showRuns !== false, shareUsage: s.shareUsage === true }; });
chrome.storage.onChanged.addListener((c, area) => {
  if (area !== "local" || !c.settings) return;
  settings = { showRuns: c.settings.newValue?.showRuns !== false, shareUsage: c.settings.newValue?.shareUsage === true };
  if (run && !settings.showRuns) banner(run, null);
});

// ------------------------------------------------------------------ usage
//
// Counts only: how many sessions and tests run through the extension. Kept on
// this computer by default; sent to Analite (app.analite.dev) only if the
// person turns on "Share anonymous usage counts" in the popup (counts, random
// ID, version and OS only; never a URL, page, site, test name or anything
// typed). Development builds (manifest with `key`, as the tests load it) count
// locally and send nothing.

const USAGE_URL = "https://app.analite.dev/collect/batch";
const USAGE_SITE = "commonshell-browser-link";
const SENDS_USAGE = !chrome.runtime.getManifest().key;

async function count(event, props = {}) {
  await loaded;
  const { usage = { sessions: 0, tests: 0, passed: 0 }, usageId } = await chrome.storage.local.get(["usage", "usageId"]);
  if (event === "session_allowed") usage.sessions++;
  if (event === "test_finished") { usage.tests++; if (props.passed === "yes") usage.passed++; }
  if (!settings.shareUsage) {
    await chrome.storage.local.set({ usage });
    return;
  }
  let id = usageId;
  if (!id) id = [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
  await chrome.storage.local.set({ usage, usageId: id });
  if (!SENDS_USAGE) return;
  const ep = JSON.stringify({ v: chrome.runtime.getManifest().version, ...props });
  const pf = /Mac OS X/.test(navigator.userAgent) ? "macos" : /Windows/.test(navigator.userAgent) ? "windows" : /CrOS/.test(navigator.userAgent) ? "chromeos" : "linux";
  fetch(USAGE_URL, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ sid: USAGE_SITE, hits: [{ e: event, ep, pf, uid: id }] }) }).catch(() => {});
}

// ------------------------------------------------------------------ device

// Which relays the link uses: n0's public ones, or your own
// ({mode: "own", urls: [...], token?}). Stored in chrome.storage.local.relay.
async function getRelay() {
  return (await chrome.storage.local.get("relay")).relay ?? { mode: "n0" };
}

let device = null;
let deviceObj = null; // the started device, for relay_up()

// How agents reach this browser:
//   local   "This computer": a relay Commonshell runs on 127.0.0.1 (the
//           default; nothing leaves this computer)
//   public  "Over relay": n0's public relays (a third party; only once picked)
//   custom  "Over relay" with the person's own relay URL (myRelay)
const LOCAL_RELAY = "http://127.0.0.1:3340";
async function connection() {
  const got = await chrome.storage.local.get(["connect", "myRelay", "relay"]);
  // Before 0.5: { relay: url } meant a relay of your own. "remote" (Over SSH, gone) is now local.
  const myRelay = got.myRelay ?? got.relay ?? "";
  const mode = ["local", "public", "custom"].includes(got.connect) ? got.connect : got.relay ? "custom" : "local";
  return { mode: mode === "custom" && !myRelay ? "local" : mode, myRelay };
}
const relayUrl = (c) => (c.mode === "local" ? LOCAL_RELAY : c.mode === "custom" ? c.myRelay : "");
function getDevice() {
  device ??= (async () => {
    await init({ module_or_path: chrome.runtime.getURL("pkg/cs_web_bg.wasm") });
    const { key } = await chrome.storage.local.get("key");
    const relay = relayUrl(await connection());
    const d = await CsDevice.start(key ?? undefined, relay || undefined);
    deviceObj = d;
    if (!key) await chrome.storage.local.set({ key: d.secret() });
    return d;
  })().catch((e) => { device = null; throw e; });
  return device;
}

function browserName() {
  const ua = navigator.userAgent;
  const os = /Mac OS X/.test(ua) ? "Mac" : /Windows/.test(ua) ? "Windows" : /CrOS/.test(ua) ? "ChromeOS" : "Linux";
  return `Chrome on ${os}`;
}

function newToken() {
  const b = crypto.getRandomValues(new Uint8Array(24));
  return btoa(String.fromCharCode(...b)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

async function token() {
  let { token: t } = await chrome.storage.local.get("token");
  if (!t) await chrome.storage.local.set({ token: (t = newToken()) });
  return t;
}

// Show the code and take connections until the worker stops.
let accepting = false;

// On/off (the popup's switch): off, no agent can connect and none stays.
async function isEnabled() { return (await chrome.storage.local.get("enabled")).enabled !== false; }
async function setEnabled(on) {
  await chrome.storage.local.set({ enabled: !!on });
  if (on) { link = { state: "starting", code: link.code, error: null }; listen(); return; }
  await endRun("disabled");
  for (const a of agents) a.close();
  agents.clear();
  const old = device;
  device = null;
  deviceObj = null;
  accepting = false;
  link = { state: "off", code: link.code, error: null };
  await (await old?.catch(() => null))?.shutdown?.().catch(() => {});
}
async function listen() {
  if (!(await isEnabled())) { link = { state: "off", code: link.code, error: null }; return; }
  const mine = device ?? getDevice();
  try {
    const d = await getDevice();
    link = { state: "online", code: await d.listen(await token(), browserName()), error: null };
    // Made before the relay answered: make it again once it does, so it names the relay.
    if (!codeHasRelay(link.code)) {
      (async () => {
        while (device === mine && !codeHasRelay(link.code)) {
          await new Promise((r) => setTimeout(r, 1000));
          if (device === mine && d.relay_up()) link = { ...link, code: await d.listen(await token(), browserName()) };
        }
      })().catch(() => {});
    }
    if (accepting) return;
    accepting = true;
    for (;;) {
      const agent = await d.accept();
      if (!agent) break;
      if (device !== mine) { agent.close(); break; } // a device on another relay took over
      serve(agent);
    }
  } catch (e) {
    if (device === mine) link = { state: "offline", code: link.code, error: String(e?.message ?? e) };
  }
  if (device === mine) accepting = false;
}

// The same key on another relay: a new code. Agents on the old one reconnect with it.
async function restart() {
  for (const a of agents) a.close();
  const old = device;
  device = null;
  deviceObj = null;
  accepting = false;
  link = { state: "starting", code: null, error: null };
  await (await old?.catch(() => null))?.shutdown?.().catch(() => {});
  listen(); // runs on, accepting agents
  // The code is made at once for a relay on this computer or your own; wait a bit for it.
  for (let i = 0; i < 30 && link.state === "starting"; i++) await new Promise((r) => setTimeout(r, 100));
}

function codeHasRelay(code) {
  try { return JSON.parse(atob(code.slice(5).replace(/-/g, "+").replace(/_/g, "/"))).addr.addrs.some((a) => a.Relay); } catch { return false; }
}

// A new token: old codes stop working, and agents connected with them leave.
async function newCode() {
  await chrome.storage.local.set({ token: newToken() });
  for (const a of agents) a.close();
  await listen();
}

// ------------------------------------------------------------------ agents

async function serve(agent) {
  const out = await removedList();
  if (out.peers.includes(agent.peer())) { agent.close(); return; }
  ids.set(agent, nextId++);
  agents.add(agent);
  for (;;) {
    const raw = await agent.next_request().catch(() => undefined);
    if (raw === undefined) break;
    const req = JSON.parse(raw);
    onRequest(agent, req.name, req.args ?? {}).then(
      (v) => agent.reply(req.id, true, JSON.stringify(v ?? null)),
      (e) => agent.reply(req.id, false, String(e?.message ?? e)),
    ).catch(() => {});
  }
  agents.delete(agent);
  if (run?.agent === agent) endRun("link_lost");
}

// Who is connected: [{client, devices}], e.g. Claude Code from 1 device.
function connected() {
  return [...agents].map((a) => ({ id: ids.get(a), client: a.client(), peer: a.peer().slice(0, 10), machine: "", here: null, ips: [], ...where.get(a) }));
}

// Remove (popup): disconnect a client and keep it out until New.
async function removeAgent(id) {
  const agent = [...agents].find((a) => ids.get(a) === id);
  if (!agent) return;
  const out = await removedList();
  out.peers = [...new Set([...out.peers, agent.peer()])].slice(-200);
  const w = where.get(agent);
  if (w?.machine) out.who = [...new Set([...out.who, whoKey(agent.client(), w.machine)])].slice(-200);
  await chrome.storage.local.set({ removed: out });
  if (run?.agent === agent) endRun("removed");
  refused.add(agent);
  agents.delete(agent);
  agent.close();
}

async function onRequest(agent, name, args) {
  if (refused.has(agent)) throw new Error("removed in the browser's popup: ask for a new code");
  if (name === "test_start") {
    const err = checkNonce(args.nonce) ?? checkRunName(args.run) ?? checkFrom(args.from);
    if (err) throw new Error(err);
    if (run?.nonce === args.nonce || ended.has(args.nonce)) throw new Error("that run was already asked for");
    return start(agent, args);
  }
  if (name === "whoami") return whoami(agent, args);
  if (name === "test_call") {
    if (!run || run.agent !== agent || run.nonce !== args.nonce) throw new Error(`detached: ${ended.get(args.nonce) ?? "not_running"}`);
    try {
      return await runAction(run, String(args.action), args.args ?? {});
    } finally {
      if (args.action === "detach") endRun("closed");
    }
  }
  throw new Error(`unknown request: ${name}`);
}

// A command that loses the debugger to a page load: wait for the reattach, then
// a navigation counts as done (the tab is loading it) and anything else runs again.
async function runAction(r, action, args) {
  const what = action === "cdp" ? String(args.method ?? "") : action;
  const navigating = action === "navigate" || /^Page\.(navigate|reload)$/.test(what) || (what === "Runtime.evaluate" && /location\.(reload|assign|replace|href\s*=)/.test(String(args.params?.expression ?? "")));
  if (!["side_step", "progress", "info", "wait_load", "recording", "state", "logs", "requests"].includes(action)) r.last = navigating ? `${what === "navigate" ? "navigation" : what} to ${args.url ?? args.params?.url ?? "a new page"}` : what;
  if (navigating) note(r.last);
  for (let attempt = 0; ; attempt++) {
    if (r.moving) await r.moving;
    if (run !== r) throw new Error(`detached: ${ended.get(r.nonce) ?? "not_running"}`);
    try {
      return await untilDialog(r, action, args);
    } catch (e) {
      if (!isDetachError(e) || attempt > 0) throw e;
      for (let i = 0; i < 10 && !r.moving && run === r; i++) await sleep(50); // the detach event comes just after
      if (!r.moving) throw e;
      await r.moving;
      if (run !== r) throw new Error(`detached: ${ended.get(r.nonce) ?? "not_running"}`);
      if (navigating) return { reattached: true };
    }
  }
}

// ---------------------------------------------------------- what the page does
//
// With `watch` (test_start; the MCP server asks for it) the worker follows the
// page: dialogs, console messages, requests and the tabs it opens. Kept in
// memory for the session only.

const LOG_MAX = 300;
const keep = (list, item) => { list.push(item); if (list.length > LOG_MAX) list.shift(); };

async function watch(r) {
  if (!r.watch) return;
  for (const domain of ["Page", "Runtime", "Network"]) await chrome.debugger.sendCommand({ tabId: r.tab }, `${domain}.enable`).catch(() => {});
}

const logText = (a) => String(a.value ?? a.description ?? (a.preview ? JSON.stringify(Object.fromEntries((a.preview.properties ?? []).map((p) => [p.name, p.value]))) : a.type));
chrome.debugger.onEvent.addListener((source, method, p) => {
  const r = run;
  if (!r?.watch || source.tabId !== r.tab) return;
  if (method === "Page.javascriptDialogOpening") {
    r.dialog = { type: p.type, message: String(p.message ?? "").slice(0, 1000), ...(p.type === "prompt" ? { default: p.defaultPrompt ?? "" } : {}) };
    for (const tell of [...r.waiting]) tell();
  } else if (method === "Page.javascriptDialogClosed") {
    r.dialog = null;
  } else if (method === "Runtime.consoleAPICalled") {
    keep(r.logs, { level: p.type === "warning" ? "warn" : p.type, text: (p.args ?? []).map(logText).join(" ").slice(0, 1000), at: Math.round(p.timestamp) });
  } else if (method === "Runtime.exceptionThrown") {
    const d = p.exceptionDetails ?? {};
    keep(r.logs, { level: "exception", text: String(d.exception?.description ?? d.text ?? "").slice(0, 1000), where: d.url ? `${d.url}:${(d.lineNumber ?? 0) + 1}` : undefined, at: Math.round(p.timestamp) });
  } else if (method === "Network.requestWillBeSent") {
    keep(r.requests, { id: p.requestId, method: p.request.method, url: String(p.request.url).slice(0, 500), type: p.type, status: null, start: p.timestamp });
  } else if (method === "Network.responseReceived") {
    const q = r.requests.findLast((x) => x.id === p.requestId);
    if (q) { q.status = p.response.status; q.ms = Math.round((p.timestamp - q.start) * 1000); }
  } else if (method === "Network.loadingFailed") {
    const q = r.requests.findLast((x) => x.id === p.requestId);
    if (q) q.error = p.canceled ? "canceled" : String(p.errorText ?? "failed");
  }
});

// A dialog (alert, confirm, prompt, beforeunload) stops the page: every
// command would wait for its answer. Say so at once instead.
async function untilDialog(r, action, args) {
  const answers = action === "cdp" && args.method === "Page.handleJavaScriptDialog";
  if (!r.watch || answers || !["cdp", "navigate", "screenshot"].includes(action)) return runActionOnce(r, action, args);
  const said = () => new Error(`dialog: ${JSON.stringify(r.dialog)}`);
  if (r.dialog) throw said();
  let tell;
  const opened = new Promise((_, reject) => { tell = () => reject(said()); });
  r.waiting.add(tell); // several commands can wait at once
  const work = runActionOnce(r, action, args);
  work.catch(() => {}); // it may end after the dialog did
  try { return await Promise.race([work, opened]); } finally { r.waiting.delete(tell); }
}

// The session's tab: its own, or one that a page in it opened.
async function useTab(r, id) {
  if (id === r.tab) return;
  const from = r.tab;
  await chrome.debugger.attach({ tabId: id }, "1.3");
  if (rec.on) await recordStop();
  if (r.banner) banner(r, null);
  r.tab = id;
  r.dialog = null;
  r.created = false;
  r.back = [...r.back.filter((t) => t !== id), from];
  await chrome.debugger.detach({ tabId: from }).catch(() => {});
  await chrome.storage.session.set({ activeTab: id });
  await watch(r);
  if (settings.showRuns) chrome.tabs.update(id, { active: true }).catch(() => {});
  markTab(r);
}

// The session's tab closed. One that a page had opened (a sign-in window):
// back to the tab before it. Otherwise the session is over.
function tabGone(r, tabId) {
  if (run !== r || r.tab !== tabId) return;
  const back = r.back.pop();
  if (back == null) return void endRun("tab_closed");
  r.tab = back;
  r.dialog = null;
  const p = (async () => {
    try {
      await chrome.debugger.attach({ tabId: back }, "1.3");
      await chrome.storage.session.set({ activeTab: back });
      await watch(r);
      if (settings.showRuns) chrome.tabs.update(back, { active: true }).catch(() => {});
      markTab(r);
    } catch { if (run === r) endRun("tab_closed"); }
  })();
  r.moving = p;
  p.finally(() => { if (r.moving === p) r.moving = null; });
}

async function runActionOnce(r, action, args) {
  const target = { tabId: r.tab };
  switch (action) {
    case "cdp": {
      const method = String(args.method ?? "");
      const params = args.params ?? {};
      if (!/^[A-Za-z]+\.[A-Za-z]+$/.test(method)) throw new Error(`not a DevTools command: ${method}`);
      if (method === "Page.captureScreenshot") return withoutBanner(r, () => chrome.debugger.sendCommand(target, method, params));
      if (!r.side) { const what = agentStep(method, params); if (what) banner(r, `${r.from}: ${what}`); }
      return chrome.debugger.sendCommand(target, method, params);
    }
    case "navigate": {
      if (!r.side) banner(r, `${r.from}: open ${args.url}`);
      const res = await chrome.debugger.sendCommand(target, "Page.navigate", { url: args.url });
      if (res?.errorText) throw new Error(`navigation failed: ${res.errorText}`);
      return res;
    }
    case "screenshot": {
      const res = await withoutBanner(r, () => chrome.debugger.sendCommand(target, "Page.captureScreenshot", { format: "png" }));
      return { format: "png", data: res.data };
    }
    case "info": {
      const tab = await chrome.tabs.get(r.tab);
      return { tab: tab.id, url: tab.url ?? "", title: tab.title ?? "", status: tab.status, reattached: r.reattached ?? 0 };
    }
    case "wait_load": return waitLoad(r, args);
    case "state": { // the open dialog, and the session's tabs
      const ids = [...new Set([...r.back, r.tab, ...r.opened])];
      const tabs = (await Promise.all(ids.map((id) => chrome.tabs.get(id).catch(() => null)))).filter(Boolean);
      return { dialog: r.dialog, tabs: tabs.map((t) => ({ tab: t.id, url: t.url || t.pendingUrl || "", title: t.title ?? "", current: t.id === r.tab })) };
    }
    case "use_tab": {
      const id = Number(args.tab);
      if (id !== r.tab && !r.back.includes(id) && !r.opened.includes(id)) throw new Error(`tab ${args.tab} isn't one of this session's tabs`);
      await useTab(r, id);
      return { tab: id };
    }
    case "logs": return { logs: r.logs };
    case "requests": return { requests: r.requests.map(({ id, start, ...q }) => q) };
    case "side_step": return addTried(r, args); // what the agent tried, as a .side command
    case "detach":
      return { detached: true };
    case "progress": // cs test: the .side being run, then each step
      showProgress(r, args);
      return {};
    case "recording": // what the person showed: Selenium IDE commands
      return { recording: rec.on, url: rec.url, steps: rec.steps };
    default:
      throw new Error(`unknown action: ${action}`);
  }
}

// The test being run, for the popup: {name, steps: [{command, target, value, state, error, ms}], passed}.
function showProgress(r, e) {
  if (e.type === "run_start") {
    r.side = { name: String(e.name ?? "").slice(0, 200), url: String(e.base_url ?? "").slice(0, 2000), passed: null, steps: (e.steps ?? []).slice(0, 1000).map((c) => ({ index: c.index, command: String(c.command), target: String(c.target ?? ""), value: String(c.value ?? ""), state: "waiting" })) };
  } else if (e.type === "step" && r.side) {
    const step = r.side.steps.find((c) => c.index === e.index);
    if (step) Object.assign(step, { state: String(e.state), error: e.error ? String(e.error).slice(0, 500) : null, ms: e.ms ?? null });
    if (step && e.state === "running") banner(r, `Step ${r.side.steps.indexOf(step) + 1} of ${r.side.steps.length}: ${[step.command, step.target, step.value].filter(Boolean).join("  ")}`);
  } else if (e.type === "run_end" && r.side) {
    r.side.passed = !!e.passed;
    count("test_finished", { passed: e.passed ? "yes" : "no", steps: r.side.steps.length });
  }
}

// ---------------------------------------------------------- show what runs
//
// With "Show what runs" on (popup), the test tab comes to the front, the page
// gets a blinking border for as long as an agent has the tab, and a banner at
// the bottom says what is being done. Off: the tab stays in the background and
// the page is left alone.
//
// Built without innerHTML or <style>: pages with Trusted Types or a strict
// style-src would block those. The page removes it by itself when the worker
// stops renewing it (Cancel on Chrome's debugging bar detaches before we can).

const MARK_RENEW_MS = 2000;
const MARK_EXPIRES_MS = 7000;

const BANNER = `(t) => {
  let h = document.getElementById('__cs_run');
  clearTimeout(window.__csRunTimer);
  if (!t) { h?.remove(); return; }
  if (!h) {
    h = document.createElement('cs-run'); h.id = '__cs_run';
    const root = h.attachShadow({ mode: 'open' });
    const add = (part, css) => { const e = document.createElement('div'); e.setAttribute('part', part); e.style.cssText = css; root.append(e); return e; };
    const border = add('border', 'position:fixed;inset:0;z-index:2147483647;box-sizing:border-box;border:4px solid #f0b232;box-shadow:inset 0 0 18px #f0b232;pointer-events:none');
    add('label', 'position:fixed;left:12px;bottom:12px;z-index:2147483647;max-width:min(640px,90vw);padding:7px 12px;border-radius:8px;background:#161c19;color:#fff;border-left:3px solid #f0b232;font:600 13px/1.35 system-ui,sans-serif;box-shadow:0 2px 10px #0004;pointer-events:none;overflow-wrap:anywhere');
    document.documentElement.append(h);
    if (!matchMedia('(prefers-reduced-motion: reduce)').matches) border.animate([{ opacity: 1 }, { opacity: 0.2 }, { opacity: 1 }], { duration: 1400, iterations: Infinity, easing: 'ease-in-out' });
  }
  h.style.display = '';
  h.shadowRoot.lastChild.textContent = 'Commonshell · ' + t;
  window.__csRunTimer = setTimeout(() => h.remove(), ${MARK_EXPIRES_MS});
}`;

// The toolbar icon while an agent has a tab. Chrome cuts badges at 23px, so
// "In use" doesn't fit: the badge says USE and the tooltip says it in full.
function inUse(from) {
  chrome.action.setBadgeText({ text: from ? "USE" : "" });
  chrome.action.setBadgeBackgroundColor({ color: "#b97f05" });
  chrome.action.setTitle({ title: from ? `In use by ${from}` : chrome.runtime.getManifest().action.default_title });
}

function banner(r, text) {
  if (text && !settings.showRuns) return;
  r.banner = text;
  if (text && r.capturing) return; // drawn again after the screenshot
  const expression = `(${BANNER})(${JSON.stringify(text ? text.slice(0, 200) : null)})`;
  chrome.debugger.sendCommand({ tabId: r.tab }, "Runtime.evaluate", { expression }).catch(() => {});
}

// Draw it again: on a new page, and to keep it from expiring.
function markTab(r) { banner(r, r.banner ?? `${r.from} is using this tab`); }
setInterval(() => { if (run && !run.dialog) markTab(run); }, MARK_RENEW_MS);
chrome.tabs.onUpdated.addListener((id, c) => { if (run && id === run.tab && c.status) markTab(run); });

// Screenshots are of the page, not of the border and banner.
async function withoutBanner(r, capture) {
  if (!r.banner) return capture();
  r.capturing = (r.capturing ?? 0) + 1;
  try {
    await chrome.debugger.sendCommand({ tabId: r.tab }, "Runtime.evaluate", { expression: "{ const h = document.getElementById('__cs_run'); if (h) h.style.display = 'none'; }" }).catch(() => {});
    return await capture();
  } finally {
    r.capturing--;
    if (run === r && r.banner) banner(r, r.banner);
  }
}

// What an agent's DevTools command does, in words (null: not worth showing).
function agentStep(method, p) {
  if (method === "Input.dispatchMouseEvent" && p.type === "mousePressed") return "click";
  if (method === "Input.insertText") return `type "${String(p.text ?? "").slice(0, 60)}"`;
  if (method === "Input.dispatchKeyEvent" && /keydown/i.test(p.type)) return `press ${p.key ?? ""}`;
  if (method === "Page.navigate") return `open ${p.url}`;
  return null;
}

// ------------------------------------------------------------------ record

async function recordStart() {
  if (!run) throw new Error("recording works in the tab of a session you allowed");
  if (rec.on) return;
  const target = { tabId: run.tab };
  const tab = await chrome.tabs.get(run.tab);
  await chrome.debugger.sendCommand(target, "Runtime.enable");
  await chrome.debugger.sendCommand(target, "Runtime.addBinding", { name: BINDING });
  const { identifier } = await chrome.debugger.sendCommand(target, "Page.addScriptToEvaluateOnNewDocument", { source: RECORDER });
  await chrome.debugger.sendCommand(target, "Runtime.evaluate", { expression: `${RECORDER}; ${RECORDER_ON}` });
  rec = { on: true, url: tab.url ?? "", steps: [], script: identifier, tab: run.tab };
}

async function recordStop() {
  if (!rec.on) return;
  rec.on = false;
  const target = { tabId: rec.tab };
  await chrome.debugger.sendCommand(target, "Runtime.evaluate", { expression: RECORDER_OFF }).catch(() => {});
  await chrome.debugger.sendCommand(target, "Page.removeScriptToEvaluateOnNewDocument", { identifier: rec.script }).catch(() => {});
  await chrome.debugger.sendCommand(target, "Runtime.removeBinding", { name: BINDING }).catch(() => {});
}

chrome.debugger.onEvent.addListener((source, method, params) => {
  if (!rec.on || source.tabId !== rec.tab || method !== "Runtime.bindingCalled" || params?.name !== BINDING) return;
  try {
    const step = JSON.parse(params.payload);
    if (step && typeof step.command === "string" && typeof step.target === "string") addStep(rec.steps, step);
  } catch {}
});

// ------------------------------------------------------- where / start / end

// Where the agent runs. It names its computer and serves the run-free check
// URL on its own 127.0.0.1: only an agent on this computer can answer it.
async function whoami(agent, args) {
  const machine = checkMachine(args.machine) ? "" : args.machine.trim();
  let here = false;
  if (!checkHereUrl(args.here)) {
    try {
      const res = await fetch(args.here, { cache: "no-store", credentials: "omit", signal: AbortSignal.timeout(2000) });
      here = res.ok && (await res.text()).trim() === new URL(args.here).pathname.slice(1);
    } catch {}
  }
  const ips = checkIps(args.ips) ? [] : args.ips;
  if (machine && (await removedList()).who.includes(whoKey(agent.client(), machine))) {
    refused.add(agent);
    agents.delete(agent);
    setTimeout(() => agent.close(), 500); // after this answer reaches it
    throw new Error("removed in the browser's popup: ask for a new code");
  }
  where.set(agent, { machine, here, ips: here ? ["127.0.0.1"] : ips });
  return { here, machine };
}

let spare = null; // the tab of a session that failed, for the next start

// The .side commands an agent tried (side_step from the MCP server), kept
// across sessions until Clear: {steps: [{command, target, value, ok, error, run, url, at}]}.
const TRIED_MAX = 300;
const SIDE_COMMANDS = new Set(["open", "click", "type", "sendKeys", "select", "check", "uncheck", "mouseOver", "executeScript", "runScript", "assertText", "assertTitle", "assertElementPresent", "waitForElementPresent", "pause", "echo"]);
let tried = { steps: [] };
const triedLoaded = chrome.storage.local.get("tried").then(({ tried: t }) => { if (Array.isArray(t?.steps)) tried = { steps: t.steps.slice(-TRIED_MAX) }; });
async function saveTried() { await chrome.storage.local.set({ tried }); }
async function addTried(r, a) {
  const command = String(a.command ?? "");
  if (!SIDE_COMMANDS.has(command)) throw new Error(`not a .side command: ${command}`);
  const str = (v, n) => String(v ?? "").slice(0, n);
  await triedLoaded;
  const tab = await chrome.tabs.get(r.tab).catch(() => null);
  tried.steps.push({ command, target: str(a.target, 500), value: str(a.value, 2000), ok: a.ok !== false, ...(a.error ? { error: str(a.error, 300) } : {}), run: str(r.runName, 200), from: str(r.from, 80), url: str(tab?.url, 500), at: Date.now() });
  if (tried.steps.length > TRIED_MAX) tried.steps.splice(0, tried.steps.length - TRIED_MAX);
  await saveTried();
  return {};
}

// The tab an agent asked for: url_contains (any window, whatever has focus),
// "active" (the active tab of the Chrome window used last), or null: a new tab.
async function pickTab(args) {
  const recent = (tabs) => tabs.sort((a, b) => (b.active - a.active) || ((b.lastAccessed ?? 0) - (a.lastAccessed ?? 0)))[0];
  if (args.url_contains != null) {
    const want = String(args.url_contains);
    if (!want || want.length > 500) throw new Error("url_contains must be 1 to 500 characters");
    const tab = recent((await chrome.tabs.query({ windowType: "normal" })).filter((t) => (t.url || t.pendingUrl || "").includes(want)));
    if (!tab) throw new Error(`no tab's URL contains "${want}"`);
    return tab;
  }
  if (args.tab !== "active") return null;
  // When Chrome isn't the front app, "last focused" can be a popup or DevTools
  // window: fall back to the normal window used last, then any active tab.
  let [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true, windowType: "normal" });
  if (!tab) {
    const w = await chrome.windows.getLastFocused({ windowTypes: ["normal"] }).catch(() => null);
    if (w) [tab] = await chrome.tabs.query({ active: true, windowId: w.id });
  }
  tab ??= recent(await chrome.tabs.query({ active: true, windowType: "normal" }));
  if (!tab) throw new Error("this browser has no open window with a tab");
  return tab;
}

// A run starts at once: in a new tab, the active tab (tab: "active") or the tab with url_contains.
async function start(agent, args) {
  if (run) throw new Error(`another session is already running in this browser (${run.runName}): wait for it, or ask the person to press Stop in the Browser Link popup`);
  let tab = await pickTab(args);
  let created = false;
  if (!tab) {
    // A tab a failed session left: use it again rather than open one more.
    tab = spare != null ? await chrome.tabs.get(spare).catch(() => null) : null;
    spare = null;
    tab ??= await chrome.tabs.create({ url: "about:blank", active: settings.showRuns });
    created = true;
  }
  try {
    await chrome.debugger.attach({ tabId: tab.id }, "1.3");
  } catch (e) {
    if (created) chrome.tabs.remove(tab.id).catch(() => {});
    throw new Error(`can't use tab ${tab.id} (${tab.url || tab.pendingUrl || "?"}): ${e?.message ?? e}`);
  }
  run = { agent, nonce: args.nonce, runName: args.run, from: args.from ?? "An AI agent", tab: tab.id, side: null, created, last: "start", watch: args.watch === true, dialog: null, logs: [], requests: [], opened: [], back: [], waiting: new Set() };
  await chrome.storage.session.set({ activeTab: tab.id });
  await watch(run);
  count("session_allowed", { agent: run.from === "Commonshell" ? "commonshell" : "mcp" });
  inUse(run.from);
  if (settings.showRuns) {
    chrome.tabs.update(tab.id, { active: true }).catch(() => {});
    chrome.windows.update(tab.windowId, { focused: true }).catch(() => {});
  }
  markTab(run);
  return { type: "hello", version: 1, nonce: args.nonce, tab: tab.id, url: tab.pendingUrl || tab.url || "about:blank", full_access: true, domains: [] };
}

// Until the tab has finished loading a page other than `before` (Chrome's own
// tab events, so a reattach in between doesn't matter), or `ms` passed: where it is.
function waitLoad(r, args) {
  const ms = Math.min(Math.max(Number(args.ms) || 60_000, 1000), 180_000);
  const before = typeof args.before === "string" ? args.before : null;
  const done = (t) => t.status === "complete" && (before === null || (t.url ?? "") !== before);
  return new Promise((resolve) => {
    let over = false;
    const finish = async (timedOut) => {
      if (over) return;
      over = true;
      clearTimeout(timer);
      chrome.tabs.onUpdated.removeListener(onUpdated);
      if (!timedOut) await sleep(100);
      const t = await chrome.tabs.get(r.tab).catch(() => null);
      resolve({ url: t?.url || t?.pendingUrl || "", title: t?.title ?? "", status: t ? t.status : "closed", timedOut, reattached: r.reattached ?? 0 });
    };
    const onUpdated = (id, _c, t) => { if (id === r.tab && done(t)) finish(false); };
    const timer = setTimeout(() => finish(true), ms);
    chrome.tabs.onUpdated.addListener(onUpdated);
    chrome.tabs.get(r.tab).then((t) => { if (done(t)) finish(false); }, () => finish(true));
  });
}

// The agent learns why on its next call ("detached: <why>").
async function endRun(why) {
  const r = run;
  if (!r) return;
  run = null;
  if (r.banner) banner(r, null);
  if (r.side) lastSide = r.side;
  if (rec.on) await recordStop();
  ended.set(r.nonce, why);
  if (r.created && !["closed", "tab_closed", "canceled_by_user"].includes(why)) spare = r.tab;
  if (ended.size > 20) ended.delete(ended.keys().next().value);
  await chrome.debugger.detach({ tabId: r.tab }).catch(() => {});
  await chrome.storage.session.remove("activeTab");
  inUse(null);
}

// What happened to tabs lately, to explain a lost tab ("target_closed; …").
const trail = [];
function note(what) { trail.push(`${((Date.now() % 100000) / 1000).toFixed(1)}s ${what}`); if (trail.length > 12) trail.shift(); }
chrome.tabs.onCreated.addListener((t) => { if (run?.watch && t.openerTabId === run.tab) run.opened.push(t.id); });
chrome.tabs.onCreated.addListener((t) => { if (run) note(`tab ${t.id} opened${t.openerTabId != null ? ` from ${t.openerTabId}` : ""} ${t.pendingUrl || t.url || ""}`); });
chrome.tabs.onUpdated.addListener((id, c) => { if (run && id === run.tab && (c.status || c.url || c.discarded)) note(`tab ${id} ${c.status ?? ""} ${c.url ?? ""}${c.discarded ? " discarded" : ""}`.trim()); });

chrome.debugger.onDetach.addListener((source, reason) => {
  if (!run || source.tabId !== run.tab) return;
  note(`debugger detached from ${source.tabId}: ${reason}`);
  if (reason !== "target_closed") return endRun(reason); // canceled_by_user
  // Loading a page can swap the tab's process (a cross-site navigation, a
  // redirect to a sign-in host): Chrome detaches though the tab lives on.
  // The session belongs to the tab: attach to it again and carry on. (If
  // Chrome swaps the whole tab, tabs.onReplaced follows the new one.)
  // Queued after a reattach already under way: the page can swap more than once.
  const r = run;
  const p = (r.moving ?? Promise.resolve()).then(() => (run === r && r.tab === source.tabId ? reattach(r, source.tabId) : null));
  r.moving = p;
  p.finally(() => { if (r.moving === p) r.moving = null; });
});

const sleep = (ms) => new Promise((res) => setTimeout(res, ms));
const isDetachError = (e) => /detached|not attached|target closed|no tab with given id|cannot find context/i.test(String(e?.message ?? e));

async function reattach(r, tabId) {
  let why = "";
  try {
    for (let i = 0; i < 60; i++) { // ~15 s: a sign-in redirect can take a while
      await sleep(i ? 250 : 100);
      if (run !== r) return;
      if (r.tab !== tabId) return; // tabs.onReplaced took over
      const t = await chrome.tabs.get(tabId).catch(() => null);
      if (!t) return void tabGone(r, tabId);
      try {
        await chrome.debugger.attach({ tabId }, "1.3");
      } catch (e) {
        if (!/already attached/i.test(String(e?.message))) { why = String(e?.message ?? e); continue; }
      }
      note(`reattached to ${tabId} at ${t.url || t.pendingUrl}`);
      r.reattached = (r.reattached ?? 0) + 1;
      r.dialog = null;
      await watch(r);
      if (rec.on && rec.tab === tabId) { const steps = rec.steps; rec.on = false; await recordStart().catch(() => {}); rec.steps = steps; }
      return;
    }
    const t = await chrome.tabs.get(tabId).catch(() => null);
    if (run === r) endRun(`target_closed: ${r.last} detached the debugger and attaching again failed (${why || "timed out"}); tab ${tabId} is at ${t?.url || t?.pendingUrl || "?"}; ${trail.join(" | ")}`);
  } catch (e) {
    if (run === r) endRun(`target_closed: attaching again failed (${e?.message ?? e})`);
  }
}

// The same tab, as a new page: follow it and attach again.
chrome.tabs.onReplaced.addListener((added, removed) => {
  if (run) note(`tab ${removed} replaced by ${added}`);
  if (!run || run.tab !== removed) return;
  const r = run;
  r.tab = added;
  r.moving = (async () => {
    try {
      await chrome.debugger.attach({ tabId: added }, "1.3").catch((e) => { if (!/already attached/i.test(String(e?.message))) throw e; });
      await chrome.storage.session.set({ activeTab: added });
      await watch(r);
      if (rec.on && rec.tab === removed) { const steps = rec.steps; rec.on = false; await recordStart().catch(() => {}); rec.steps = steps; }
    } catch {
      if (run === r) endRun("target_closed");
    } finally {
      r.moving = null;
    }
  })();
});

chrome.tabs.onRemoved.addListener((tabId) => {
  if (!run) return;
  run.back = run.back.filter((t) => t !== tabId);
  run.opened = run.opened.filter((t) => t !== tabId);
  tabGone(run, tabId);
});

// --------------------------------------------------------- pages and startup

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id) return false;
  handle(msg).then((v) => reply({ ok: true, ...v }), (e) => reply({ ok: false, error: String(e?.message ?? e) }));
  return true;
});

async function handle(msg) {
  switch (msg.type) {
    case "status":
      await loaded;
      if (link.state !== "online" && link.state !== "off" && !accepting) listen();
      return { ...link, enabled: link.state !== "off", tried, connection: await connection(), relayUp: !!deviceObj?.relay_up?.() && codeHasRelay(link.code), agents: connected(), settings, run: run && { run: run.runName, tab: run.tab, from: run.from, ...(where.get(run.agent) ?? {}) }, side: run?.side ?? lastSide, rec: { on: rec.on, url: rec.url, steps: rec.steps }, usage: (await chrome.storage.local.get("usage")).usage ?? { sessions: 0, tests: 0, passed: 0 } };
    case "settings": {
      const next = {
        showRuns: msg.showRuns === undefined ? settings.showRuns : msg.showRuns !== false,
        shareUsage: msg.shareUsage === undefined ? settings.shareUsage : msg.shareUsage === true,
      };
      await chrome.storage.local.set({ settings: next });
      settings = next;
      if (!next.shareUsage) await chrome.storage.local.remove("usageId");
      return { settings };
    }
    case "stop": return endRun("stopped_by_user");
    case "show-tab": { // bring the agent's tab to the front
      if (!run) throw new Error("no agent is using a tab now");
      const t = await chrome.tabs.update(run.tab, { active: true });
      await chrome.windows.update(t.windowId, { focused: true });
      return {};
    }
    case "record-start": await recordStart(); return {};
    case "record-stop": await recordStop(); return {};
    case "connection": { // how agents reach this browser: local, public or custom
      const now = await connection();
      const mode = ["local", "public", "custom"].includes(msg.mode) ? msg.mode : now.mode;
      let myRelay = now.myRelay;
      if (msg.myRelay !== undefined) {
        myRelay = String(msg.myRelay ?? "").trim().replace(/\/+$/, "");
        const bad = myRelay && checkRelayUrl(myRelay);
        if (bad) throw new Error(bad);
      }
      if (mode === "custom" && !myRelay) throw new Error("put in your relay's URL first");
      await chrome.storage.local.set({ connect: mode, myRelay });
      await chrome.storage.local.remove("relay");
      const next = { mode, myRelay };
      if (relayUrl(next) !== relayUrl(now)) await restart();
      return { connection: next };
    }
    case "record-set": { // the editor: the person's corrected steps, for the agent
      if (rec.on) throw new Error("stop recording first");
      const steps = Array.isArray(msg.steps) ? msg.steps.slice(0, 500).map((c) => ({ command: String(c.command ?? ""), target: String(c.target ?? ""), value: String(c.value ?? "") })) : [];
      rec = { ...rec, url: String(msg.url ?? rec.url), steps };
      return {};
    }
    case "editor": { // open the editor, or show the one already open
      const url = chrome.runtime.getURL(`editor.html?src=${msg.src === "recording" ? "recording" : "run"}`);
      const [open] = await chrome.tabs.query({ url });
      if (open) { await chrome.tabs.update(open.id, { active: true }); await chrome.windows.update(open.windowId, { focused: true }); }
      else await chrome.tabs.create({ url });
      return {};
    }
    case "record-clear": if (!rec.on) rec = { on: false, url: "", steps: [], script: null }; return {};
    case "new-code": await newCode(); return {};
    case "enabled": await setEnabled(msg.on); return {};
    case "tried-clear": tried.steps = []; await saveTried(); return {};
    case "remove-agent": await removeAgent(Number(msg.id)); return {};
    default:
      throw new Error("unknown message");
  }
}

// Calling an extension API keeps this worker (and so the link) running.
setInterval(() => chrome.runtime.getPlatformInfo(() => {}), KEEPALIVE_MS);
chrome.alarms.create("commonshell-link", { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(() => { if (!accepting && link.state !== "off") listen(); });

// A worker restarted mid-run lost its link: give the tab back, never reattach.
chrome.storage.session.get("activeTab").then(({ activeTab }) => {
  if (activeTab != null) chrome.debugger.detach({ tabId: activeTab }).catch(() => {});
  chrome.storage.session.remove("activeTab");
  inUse(null);
});

listen();
