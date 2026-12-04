// Commonshell Browser Link: service worker. See PROTOCOL.md.
//
// 1. The worker shows a connection code (popup). It holds this browser's key
//    and a secret token; the code is the address plus the token.
// 2. Whoever has the code (an AI agent's MCP server, `cs test --target
//    remote`) connects over an end-to-end encrypted peer-to-peer link
//    (crates/cs-web as wasm in pkg/: iroh, QUIC + TLS 1.3; relays only see
//    ciphertext) and says hello with the token.
// 3. A run starts with test_start: connect.html asks the person. On Allow the
//    worker attaches chrome.debugger to the tab they picked and runs the
//    agent's calls (test_call) there, under the rules in policy.js.

import init, { CsDevice } from "./pkg/cs_web.js";
import { checkNonce, checkRunName, checkFrom, isAllowedPage, isAllowedCommand, parseDomains, checkRelayUrl } from "./policy.js";
import { BINDING, RECORDER, RECORDER_OFF, RECORDER_ON, addStep } from "./recorder.js";

const KEEPALIVE_MS = 20_000;

const agents = new Set(); // connected agents
const asks = new Map(); // nonce -> {agent, from, runName, page, resolve}: waiting for Allow
const ended = new Map(); // nonce -> why the run ended
let run = null; // {agent, nonce, runName, from, tab, side}: the one active run
// What the person recorded in the run's tab (popup Record): {on, url, steps, script}.
let lastSide = null; // the last test's steps, still shown after its run ends
let rec = { on: false, url: "", steps: [], script: null };
let link = { state: "starting", code: null, error: null };

// The person's settings (popup): {fullAccess, domains, showRuns, shareUsage}. Read on every call.
const DEFAULTS = { fullAccess: false, domains: [], showRuns: true, shareUsage: false };
let settings = { ...DEFAULTS };
const loaded = chrome.storage.local.get("settings").then(({ settings: s }) => { if (s) settings = { ...settings, ...s }; });
chrome.storage.onChanged.addListener((c, area) => {
  if (area !== "local" || !c.settings) return;
  settings = { ...DEFAULTS, ...c.settings.newValue };
  if (run && !settings.showRuns) banner(run, null);
  // Narrower sites apply at once: a tab now outside them ends the run.
  if (run) chrome.tabs.get(run.tab).then((t) => { if (!isAllowedPage(t.url, settings)) endRun("forbidden_url"); }, () => {});
});

// ------------------------------------------------------------------ usage
//
// Counts only: how many sessions and tests run through the extension. They are
// kept here for the popup, and sent to Analite (app.analite.dev) only while the
// person has "Share anonymous usage counts" on (off by default). An event is a
// fixed name with fixed small props (never a URL, page, site, test name or
// anything typed) and a random ID, made while sharing is on and deleted when it
// is turned off. Development builds (manifest with `key`, as the tests load it)
// count locally but send nothing.

const USAGE_URL = "https://app.analite.dev/collect/batch";
const USAGE_SITE = "commonshell-browser-link";
const SENDS_USAGE = !chrome.runtime.getManifest().key;

async function count(event, props = {}) {
  await loaded;
  const { usage = { sessions: 0, tests: 0, passed: 0 }, usageId } = await chrome.storage.local.get(["usage", "usageId"]);
  if (event === "session_allowed") usage.sessions++;
  if (event === "test_finished") { usage.tests++; if (props.passed === "yes") usage.passed++; }
  await chrome.storage.local.set({ usage });
  if (!settings.shareUsage) {
    if (usageId) await chrome.storage.local.remove("usageId");
    return;
  }
  let id = usageId;
  if (!id) id = [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
  await chrome.storage.local.set({ usageId: id });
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
//   local   "This computer": a relay Commonshell runs on 127.0.0.1 (nothing leaves it)
//   remote  "A computer I SSH into": the same relay, forwarded there with ssh -R (no third party)
//   public  n0's public relays (a third party; the default)
//   custom  a relay the person hosts (myRelay)
const LOCAL_RELAY = "http://127.0.0.1:3340";
async function connection() {
  const got = await chrome.storage.local.get(["connect", "myRelay", "relay"]);
  // Before 0.5: { relay: url } meant a relay of your own.
  const myRelay = got.myRelay ?? got.relay ?? "";
  const mode = ["local", "remote", "public", "custom"].includes(got.connect) ? got.connect : got.relay ? "custom" : "public";
  return { mode: mode === "custom" && !myRelay ? "public" : mode, myRelay };
}
const relayUrl = (c) => (c.mode === "local" || c.mode === "remote" ? LOCAL_RELAY : c.mode === "custom" ? c.myRelay : "");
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

// "Over SSH", started from the popup: the Commonshell helper (cs, registered
// with `cs browser-link install`) runs the relay here and ssh -R to the host,
// so agents on that host reach this browser. Chrome keeps this worker alive
// while the helper's port is open.
const TUNNEL_HOST = "com.commonshell.browser_link";
let tunnel = { state: "off", host: "", error: null };
let tunnelPort = null;
function tunnelStart(host) {
  if (!tunnelPort) {
    const port = chrome.runtime.connectNative(TUNNEL_HOST);
    tunnelPort = port;
    port.onMessage.addListener((m) => { if (m?.type === "status") tunnel = { state: m.state, host: m.host || tunnel.host, error: m.error ?? null }; });
    port.onDisconnect.addListener(() => {
      const e = chrome.runtime.lastError?.message ?? "";
      if (tunnelPort !== port) return;
      tunnelPort = null;
      if (tunnel.state === "off") return;
      tunnel = /not found|forbidden|not allowed/i.test(e)
        ? { state: "no-helper", host: tunnel.host, error: e }
        : { state: "error", host: tunnel.host, error: e || "the Commonshell helper stopped" };
    });
  }
  tunnel = { state: "connecting", host, error: null };
  tunnelPort.postMessage({ type: "start", host });
}
function tunnelStop() {
  tunnel = { state: "off", host: tunnel.host, error: null };
  tunnelPort?.disconnect(); // the helper ends ssh and the relay when the port closes
  tunnelPort = null;
}
// Back after Chrome restarts or the worker was stopped: open it again.
chrome.storage.local.get(["tunnelOn", "sshHost", "connect"]).then(({ tunnelOn, sshHost, connect }) => {
  if (tunnelOn && sshHost && connect === "remote" && !tunnelPort) tunnelStart(sshHost);
});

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
async function listen() {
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
  for (const [nonce, ask] of asks) if (ask.agent === agent) { deny(nonce, "closed"); if (ask.page != null) chrome.tabs.remove(ask.page).catch(() => {}); }
  if (run?.agent === agent) endRun("link_lost");
}

// Who is connected: [{client, devices}], e.g. Claude Code from 1 device.
function connected() {
  const by = new Map();
  for (const a of agents) {
    if (!by.has(a.client())) by.set(a.client(), new Set());
    by.get(a.client()).add(a.peer());
  }
  return [...by].map(([client, peers]) => ({ client, devices: peers.size }));
}

async function onRequest(agent, name, args) {
  if (name === "test_start") {
    const err = checkNonce(args.nonce) ?? checkRunName(args.run) ?? checkFrom(args.from);
    if (err) throw new Error(err);
    if (asks.has(args.nonce) || ended.has(args.nonce)) throw new Error("that run was already asked for");
    return new Promise((resolve) => {
      const ask = { agent, from: args.from ?? "An AI agent", runName: args.run, page: null, resolve };
      asks.set(args.nonce, ask);
      chrome.tabs.create({ url: chrome.runtime.getURL(`connect.html?nonce=${encodeURIComponent(args.nonce)}`) }).then((page) => {
        ask.page = page.id;
        chrome.windows.update(page.windowId, { focused: true }).catch(() => {});
      });
    });
  }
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

async function runAction(r, action, args) {
  if (action === "navigate" || args.method === "Page.navigate") note(`navigate ${args.url ?? args.params?.url}`);
  if (r.moving) await r.moving; // the tab was just replaced: wait for the reattach
  const target = { tabId: r.tab };
  switch (action) {
    case "cdp": {
      const method = String(args.method ?? "");
      const params = args.params ?? {};
      if (!isAllowedCommand(method, settings)) throw new Error(`not allowed: ${method} (the person can turn on Full access in the extension)`);
      if (method === "Page.navigate" && !isAllowedPage(params.url, settings)) throw new Error(`not allowed url: ${params.url}`);
      if (method === "Page.captureScreenshot") return withoutBanner(r, () => chrome.debugger.sendCommand(target, method, params));
      if (!r.side) { const what = agentStep(method, params); if (what) banner(r, `${r.from}: ${what}`); }
      return chrome.debugger.sendCommand(target, method, params);
    }
    case "navigate": {
      if (!isAllowedPage(args.url, settings)) throw new Error(`not allowed url: ${args.url}${settings.domains.length ? ` (allowed sites: ${settings.domains.join(", ")})` : ""}`);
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
      return { tab: tab.id, url: tab.url ?? "", title: tab.title ?? "" };
    }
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
// With "Show what runs" on (popup), the test tab comes to the front and a
// banner at the bottom of the page says what is being done. Off: the tab
// stays in the background and the page is left alone.

const BANNER = `(t) => {
  let h = document.getElementById('__cs_run');
  if (!t) { h?.remove(); return; }
  if (!h) {
    h = document.createElement('cs-run'); h.id = '__cs_run';
    const root = h.attachShadow({ mode: 'open' });
    root.innerHTML = '<div style="position:fixed;left:12px;bottom:12px;z-index:2147483647;max-width:min(640px,90vw);padding:7px 12px;border-radius:8px;background:#7c3aed;color:#fff;font:600 13px/1.35 system-ui,sans-serif;box-shadow:0 2px 10px #0004;pointer-events:none;overflow-wrap:anywhere"></div>';
    document.documentElement.append(h);
  }
  h.shadowRoot.firstChild.textContent = 'Commonshell · ' + t;
}`;

function banner(r, text) {
  if (text && !settings.showRuns) return;
  r.banner = text;
  const expression = `(${BANNER})(${JSON.stringify(text ? text.slice(0, 200) : null)})`;
  chrome.debugger.sendCommand({ tabId: r.tab }, "Runtime.evaluate", { expression }).catch(() => {});
}

// Screenshots are of the page, not of the banner.
async function withoutBanner(r, capture) {
  if (!r.banner) return capture();
  const set = (v) => chrome.debugger.sendCommand({ tabId: r.tab }, "Runtime.evaluate", { expression: `{ const h = document.getElementById('__cs_run'); if (h) h.style.display = '${v}'; }` }).catch(() => {});
  await set("none");
  try { return await capture(); } finally { await set(""); }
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

// --------------------------------------------------------- allow / deny / end

async function allow(nonce, tabChoice) {
  const ask = asks.get(nonce);
  if (!ask) throw new Error("the agent stopped waiting for this run");
  if (run) throw new Error("another test is already running");
  asks.delete(nonce);
  const tab = tabChoice === "new"
    ? await chrome.tabs.create({ url: "about:blank", active: settings.showRuns })
    : await chrome.tabs.get(Number(tabChoice));
  if (!isAllowedPage(tab.pendingUrl || tab.url, settings)) throw new Error("that tab shows a page outside what this extension allows");
  await chrome.debugger.attach({ tabId: tab.id }, "1.3");
  run = { agent: ask.agent, nonce, runName: ask.runName, from: ask.from, tab: tab.id, side: null };
  await chrome.storage.session.set({ activeTab: tab.id });
  count("session_allowed", { agent: ask.from === "Commonshell" ? "commonshell" : "mcp" });
  chrome.action.setBadgeText({ text: "TEST" });
  chrome.action.setBadgeBackgroundColor({ color: "#7c3aed" });
  ask.resolve({ type: "hello", version: 1, nonce, tab: tab.id, url: tab.pendingUrl || tab.url || "about:blank", full_access: settings.fullAccess, domains: settings.domains });
  if (settings.showRuns) {
    chrome.tabs.update(tab.id, { active: true }).catch(() => {});
    chrome.windows.update(tab.windowId, { focused: true }).catch(() => {});
  }
  if (ask.page != null) chrome.tabs.remove(ask.page).catch(() => {});
}

function deny(nonce, why) {
  const ask = asks.get(nonce);
  if (!ask) return;
  asks.delete(nonce);
  ended.set(nonce, "closed");
  ask.resolve({ type: "denied", version: 1, nonce, why });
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
  if (ended.size > 20) ended.delete(ended.keys().next().value);
  await chrome.debugger.detach({ tabId: r.tab }).catch(() => {});
  await chrome.storage.session.remove("activeTab");
  chrome.action.setBadgeText({ text: "" });
}

// What happened to tabs lately, to explain a lost tab ("target_closed; …").
const trail = [];
function note(what) { trail.push(`${((Date.now() % 100000) / 1000).toFixed(1)}s ${what}`); if (trail.length > 12) trail.shift(); }
chrome.tabs.onCreated.addListener((t) => { if (run) note(`tab ${t.id} opened${t.openerTabId != null ? ` from ${t.openerTabId}` : ""} ${t.pendingUrl || t.url || ""}`); });
chrome.tabs.onUpdated.addListener((id, c) => { if (run && id === run.tab && (c.status || c.url || c.discarded)) note(`tab ${id} ${c.status ?? ""} ${c.url ?? ""}${c.discarded ? " discarded" : ""}`.trim()); });

chrome.debugger.onDetach.addListener((source, reason) => {
  if (!run || source.tabId !== run.tab) return;
  note(`debugger detached from ${source.tabId}: ${reason}`);
  if (reason !== "target_closed") return endRun(reason); // canceled_by_user
  // Chrome may swap the tab for a new one as it navigates (tabs.onReplaced,
  // which can come just after this): give it a moment before ending the run.
  const r = run;
  setTimeout(() => {
    if (run !== r || r.moving || r.tab !== source.tabId) return;
    chrome.tabs.get(r.tab).then(
      (t) => endRun(`target_closed; tab ${t.id} still open at ${t.url || t.pendingUrl} (${t.status}${t.discarded ? ", discarded" : ""}); ${trail.join(" | ")}`),
      () => endRun("tab_closed"),
    );
  }, 1000);
});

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
      if (rec.on && rec.tab === removed) { const steps = rec.steps; rec.on = false; await recordStart().catch(() => {}); rec.steps = steps; }
    } catch {
      if (run === r) endRun("target_closed");
    } finally {
      r.moving = null;
    }
  })();
});

chrome.tabs.onRemoved.addListener((tabId) => {
  if (run && tabId === run.tab) endRun("tab_closed");
  for (const [nonce, ask] of asks) if (ask.page === tabId) deny(nonce, "page_closed");
});

chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (run && tabId === run.tab && change.url && !isAllowedPage(change.url, settings)) endRun("forbidden_url");
});

// --------------------------------------------------------- pages and startup

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (sender.id !== chrome.runtime.id) return false;
  handle(msg).then((v) => reply({ ok: true, ...v }), (e) => reply({ ok: false, error: String(e?.message ?? e) }));
  return true;
});

async function handle(msg) {
  switch (msg.type) {
    case "ask": { // connect.html: what is being asked
      const ask = asks.get(msg.nonce);
      if (!ask) throw new Error("no connected agent is waiting for this run (it may have given up)");
      return { from: ask.from, run: ask.runName, busy: run ? run.runName : null, settings };
    }
    case "allow": return allow(msg.nonce, msg.tab);
    case "deny": return deny(msg.nonce, "denied");
    case "status":
      await loaded;
      if (link.state !== "online" && !accepting) listen();
      return { ...link, tunnel, connection: await connection(), relayUp: !!deviceObj?.relay_up?.() && codeHasRelay(link.code), agents: connected(), settings, run: run && { run: run.runName, tab: run.tab, from: run.from }, side: run?.side ?? lastSide, rec: { on: rec.on, url: rec.url, steps: rec.steps }, usage: (await chrome.storage.local.get("usage")).usage ?? { sessions: 0, tests: 0, passed: 0 } };
    case "settings": {
      const next = { fullAccess: msg.fullAccess === true, domains: parseDomains(msg.domains), showRuns: msg.showRuns !== false, shareUsage: msg.shareUsage === true };
      await chrome.storage.local.set({ settings: next });
      settings = next;
      if (!next.shareUsage) await chrome.storage.local.remove("usageId");
      return { settings };
    }
    case "stop": return endRun("stopped_by_user");
    case "record-start": await recordStart(); return {};
    case "record-stop": await recordStop(); return {};
    case "connection": { // how agents reach this browser: local, remote, public or custom
      const now = await connection();
      const mode = ["local", "remote", "public", "custom"].includes(msg.mode) ? msg.mode : now.mode;
      let myRelay = now.myRelay;
      if (msg.myRelay !== undefined) {
        myRelay = String(msg.myRelay ?? "").trim().replace(/\/+$/, "");
        const bad = myRelay && checkRelayUrl(myRelay);
        if (bad) throw new Error(bad);
      }
      if (mode === "custom" && !myRelay) throw new Error("put in your relay's URL first");
      if (mode !== "remote" && tunnelPort) { await chrome.storage.local.set({ tunnelOn: false }); tunnelStop(); }
      await chrome.storage.local.set({ connect: mode, myRelay });
      await chrome.storage.local.remove("relay");
      const next = { mode, myRelay };
      if (relayUrl(next) !== relayUrl(now)) await restart();
      return { connection: next };
    }
    case "tunnel-start": { // Over SSH → Connect
      const host = String(msg.host ?? "").trim();
      if (!/^[A-Za-z0-9._@:%\[\]-]{1,255}$/.test(host) || host.startsWith("-")) throw new Error("put in a host name or IP address");
      const now = await connection();
      await chrome.storage.local.set({ sshHost: host, tunnelOn: true, connect: "remote" });
      if (relayUrl(now) !== LOCAL_RELAY) await restart();
      tunnelStart(host);
      return { tunnel };
    }
    case "tunnel-stop": {
      await chrome.storage.local.set({ tunnelOn: false });
      tunnelStop();
      return { tunnel };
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
    default:
      throw new Error("unknown message");
  }
}

// Calling an extension API keeps this worker (and so the link) running.
setInterval(() => chrome.runtime.getPlatformInfo(() => {}), KEEPALIVE_MS);
chrome.alarms.create("commonshell-link", { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(() => { if (!accepting) listen(); });

// A worker restarted mid-run lost its link: give the tab back, never reattach.
chrome.storage.session.get("activeTab").then(({ activeTab }) => {
  if (activeTab != null) chrome.debugger.detach({ tabId: activeTab }).catch(() => {});
  chrome.storage.session.remove("activeTab");
  chrome.action.setBadgeText({ text: "" });
});

listen();
