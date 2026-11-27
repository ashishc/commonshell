// Commonshell Browser Link: service worker. See PROTOCOL.md.
//
// 1. Pair once: the popup sends the code from Commonshell → Settings → Phone.
// 2. The worker keeps an end-to-end encrypted peer-to-peer link to each paired
//    Mac (crates/cs-web as wasm in pkg/: iroh, QUIC + TLS 1.3, both ends
//    authenticated by their keys; relays only see ciphertext).
// 3. A Mac asks for a test run (test_start): connect.html asks the person.
//    On Allow the worker attaches chrome.debugger to the tab they picked and
//    runs the Mac's calls (test_call) there, under the rules in policy.js.

import init, { CsDevice } from "./pkg/cs_web.js";
import { checkNonce, checkRunName, checkRelayUrl, isAllowedTabUrl, isAllowedCdpMethod, parsePairCode } from "./policy.js";

const PING_MS = 20_000;
const CONNECT_MS = 12_000;
const LINK_ALARM = "commonshell-link";

const links = new Map(); // mac id -> {mac, session, online}
const asks = new Map(); // nonce -> {link, call, runName, page}: waiting for Allow
const ended = new Map(); // nonce -> why the run ended
let run = null; // {link, nonce, runName, tab}: the one active run

// ------------------------------------------------------------------ device

// Which relays the link uses: n0's public ones, or your own
// ({mode: "own", urls: [...], token?}). Stored in chrome.storage.local.relay.
async function getRelay() {
  return (await chrome.storage.local.get("relay")).relay ?? { mode: "n0" };
}

let device = null;
function getDevice() {
  device ??= (async () => {
    await init({ module_or_path: chrome.runtime.getURL("pkg/cs_web_bg.wasm") });
    const { key } = await chrome.storage.local.get("key");
    const relay = await getRelay();
    const own = relay.mode === "own" ? JSON.stringify({ urls: relay.urls, token: relay.token || undefined }) : undefined;
    const d = await CsDevice.start(key ?? undefined, own);
    if (!key) await chrome.storage.local.set({ key: d.secret() });
    return d;
  })().catch((e) => { device = null; throw e; });
  return device;
}

// Switch relays: save, leave the network, and come back on the new ones.
async function setRelay(relay) {
  await chrome.storage.local.set({ relay });
  for (const link of links.values()) link.session?.close();
  links.clear();
  const old = device;
  device = null;
  if (old) await (await old.catch(() => null))?.close();
  connectAll();
}

async function savedMacs() {
  return (await chrome.storage.local.get("macs")).macs ?? [];
}

function browserName() {
  const ua = navigator.userAgent;
  const os = /Mac OS X/.test(ua) ? "Mac" : /Windows/.test(ua) ? "Windows" : /CrOS/.test(ua) ? "ChromeOS" : "Linux";
  return `Chrome on ${os}`;
}

// ------------------------------------------------------------------- links

async function connect(mac) {
  if (links.has(mac.id)) return;
  const link = { mac, session: null, online: false };
  links.set(mac.id, link);
  let pinger;
  try {
    const d = await getDevice();
    link.session = await d.connect(JSON.stringify(mac.addr), CONNECT_MS);
    await link.session.call("remote_browser_attach", JSON.stringify({ name: browserName(), agent: navigator.userAgent, features: ["tests"] }), CONNECT_MS);
    link.online = true;
    // Traffic keeps this worker running while it waits for work.
    pinger = setInterval(() => link.session.call("remote_browser_ping", "{}", CONNECT_MS).catch(() => {}), PING_MS);
    for (;;) {
      const raw = await link.session.next_event();
      if (raw === undefined) break;
      const ev = JSON.parse(raw);
      if (ev.type === "disconnected") break;
      if (ev.type === "browser_call") onCall(link, ev.call, ev.action, ev.args ?? {});
    }
  } catch {
    // Offline or refused; the alarm tries again.
  }
  clearInterval(pinger);
  // A relay switch may have started a new link for this Mac meanwhile.
  if (links.get(mac.id) === link) links.delete(mac.id);
  if (run?.link === link) endRun("link_lost");
}

async function connectAll() {
  for (const mac of await savedMacs()) connect(mac);
}

function answer(link, call, ok, value) {
  const args = ok ? { call, ok: true, value: value ?? null } : { call, ok: false, error: String(value) };
  link.session?.call("remote_browser_result", JSON.stringify(args), CONNECT_MS).catch(() => {});
}

// ------------------------------------------------------------------ calls

async function onCall(link, call, action, args) {
  if (action === "test_start") {
    const err = checkNonce(args.nonce) ?? checkRunName(args.run);
    if (err) return answer(link, call, false, err);
    if (asks.has(args.nonce) || ended.has(args.nonce)) return answer(link, call, false, "that run was already asked for");
    const ask = { link, call, runName: args.run, page: null };
    asks.set(args.nonce, ask);
    const page = await chrome.tabs.create({ url: chrome.runtime.getURL(`connect.html?nonce=${encodeURIComponent(args.nonce)}`) });
    ask.page = page.id;
    chrome.windows.update(page.windowId, { focused: true }).catch(() => {});
    return;
  }
  if (action === "test_call") {
    if (!run || run.link !== link || run.nonce !== args.nonce) {
      return answer(link, call, false, `detached: ${ended.get(args.nonce) ?? "not_running"}`);
    }
    try {
      answer(link, call, true, await runAction(run, String(args.action), args.args ?? {}));
    } catch (e) {
      answer(link, call, false, e?.message ?? e);
    }
    if (args.action === "detach") endRun("closed");
    return;
  }
  answer(link, call, false, `unknown action: ${action}`);
}

async function runAction(r, action, args) {
  const target = { tabId: r.tab };
  switch (action) {
    case "cdp": {
      const method = String(args.method ?? "");
      const params = args.params ?? {};
      if (!isAllowedCdpMethod(method)) throw new Error(`not allowed: ${method}`);
      if (method === "Page.navigate" && !isAllowedTabUrl(params.url)) throw new Error(`not allowed url: ${params.url}`);
      return chrome.debugger.sendCommand(target, method, params);
    }
    case "navigate": {
      if (!isAllowedTabUrl(args.url)) throw new Error(`not allowed url: ${args.url}`);
      const res = await chrome.debugger.sendCommand(target, "Page.navigate", { url: args.url });
      if (res?.errorText) throw new Error(`navigation failed: ${res.errorText}`);
      return res;
    }
    case "screenshot": {
      const res = await chrome.debugger.sendCommand(target, "Page.captureScreenshot", { format: "png" });
      return { format: "png", data: res.data };
    }
    case "info": {
      const tab = await chrome.tabs.get(r.tab);
      return { tab: tab.id, url: tab.url ?? "", title: tab.title ?? "" };
    }
    case "detach":
      return { detached: true };
    default:
      throw new Error(`unknown action: ${action}`);
  }
}

// --------------------------------------------------------- allow / deny / end

async function allow(nonce, tabChoice) {
  const ask = asks.get(nonce);
  if (!ask) throw new Error("the Mac stopped waiting for this run");
  if (run) throw new Error("another test is already running");
  asks.delete(nonce);
  const tab = tabChoice === "new"
    ? await chrome.tabs.create({ url: "about:blank" })
    : await chrome.tabs.get(Number(tabChoice));
  if (!isAllowedTabUrl(tab.pendingUrl || tab.url)) throw new Error("that tab shows a page Commonshell may not test");
  await chrome.debugger.attach({ tabId: tab.id }, "1.3");
  run = { link: ask.link, nonce, runName: ask.runName, tab: tab.id };
  await chrome.storage.session.set({ activeTab: tab.id });
  chrome.action.setBadgeText({ text: "TEST" });
  chrome.action.setBadgeBackgroundColor({ color: "#7c3aed" });
  answer(ask.link, ask.call, true, { type: "hello", version: 1, nonce, tab: tab.id, url: tab.pendingUrl || tab.url || "about:blank" });
  chrome.tabs.update(tab.id, { active: true }).catch(() => {});
  if (ask.page != null) chrome.tabs.remove(ask.page).catch(() => {});
}

function deny(nonce, why) {
  const ask = asks.get(nonce);
  if (!ask) return;
  asks.delete(nonce);
  ended.set(nonce, "closed");
  answer(ask.link, ask.call, true, { type: "denied", version: 1, nonce, why });
}

// The Mac learns why on its next call ("detached: <why>").
async function endRun(why) {
  const r = run;
  if (!r) return;
  run = null;
  ended.set(r.nonce, why);
  if (ended.size > 20) ended.delete(ended.keys().next().value);
  await chrome.debugger.detach({ tabId: r.tab }).catch(() => {});
  await chrome.storage.session.remove("activeTab");
  chrome.action.setBadgeText({ text: "" });
}

chrome.debugger.onDetach.addListener((source, reason) => {
  if (run && source.tabId === run.tab) endRun(reason); // canceled_by_user or target_closed
});

chrome.tabs.onRemoved.addListener((tabId) => {
  if (run && tabId === run.tab) endRun("tab_closed");
  for (const [nonce, ask] of asks) if (ask.page === tabId) deny(nonce, "page_closed");
});

chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (run && tabId === run.tab && change.url && !isAllowedTabUrl(change.url)) endRun("forbidden_url");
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
      if (!ask) throw new Error("no paired Mac is waiting for this run (it may have given up)");
      return { mac: ask.link.mac.name, run: ask.runName, busy: run ? run.runName : null };
    }
    case "allow": return allow(msg.nonce, msg.tab);
    case "deny": return deny(msg.nonce, "denied");
    case "status": {
      const macs = (await savedMacs()).map((m) => ({ id: m.id, name: m.name, online: !!links.get(m.id)?.online }));
      const relay = await getRelay();
      return { macs, run: run && { run: run.runName, tab: run.tab, mac: run.link.mac.name }, relay: { mode: relay.mode, urls: relay.urls ?? [], hasToken: !!relay.token } };
    }
    case "set_relay": {
      if (msg.mode === "n0") {
        await setRelay({ mode: "n0" });
        return {};
      }
      const err = checkRelayUrl(msg.url);
      if (err) throw new Error(err);
      const old = await getRelay();
      // An empty token field keeps the saved token for the same relay.
      const token = msg.token?.trim() || (old.urls?.[0] === msg.url.trim() ? old.token : undefined);
      await setRelay({ mode: "own", urls: [msg.url.trim()], token });
      return {};
    }
    case "stop": return endRun("stopped_by_user");
    case "pair": {
      const code = parsePairCode(msg.code);
      if (!code) throw new Error("that isn't a Commonshell pairing code (it starts with cs1.)");
      // A Mac on its own relay: use that relay here too (it's in the code).
      await init({ module_or_path: chrome.runtime.getURL("pkg/cs_web_bg.wasm") });
      const inCode = CsDevice.relays_in_code(code);
      if (inCode) {
        const r = JSON.parse(inCode);
        const now = await getRelay();
        if (now.mode !== "own" || now.urls?.[0] !== r.urls[0] || (r.token && now.token !== r.token)) {
          await setRelay({ mode: "own", urls: r.urls, token: r.token });
        }
      }
      const mac = JSON.parse(await (await getDevice()).pair(code, browserName()));
      const macs = (await savedMacs()).filter((m) => m.id !== mac.id);
      macs.push({ id: mac.id, name: mac.name, addr: mac.addr });
      await chrome.storage.local.set({ macs });
      chrome.alarms.create(LINK_ALARM, { periodInMinutes: 0.5 });
      connect(macs.at(-1));
      return { name: mac.name };
    }
    case "unpair": {
      await chrome.storage.local.set({ macs: (await savedMacs()).filter((m) => m.id !== msg.id) });
      links.get(msg.id)?.session?.close();
      return {};
    }
    default:
      throw new Error("unknown message");
  }
}

chrome.alarms.onAlarm.addListener((a) => { if (a.name === LINK_ALARM) connectAll(); });

// A worker restarted mid-run lost its link: give the tab back, never reattach.
chrome.storage.session.get("activeTab").then(({ activeTab }) => {
  if (activeTab != null) chrome.debugger.detach({ tabId: activeTab }).catch(() => {});
  chrome.storage.session.remove("activeTab");
  chrome.action.setBadgeText({ text: "" });
});

savedMacs().then((macs) => {
  if (!macs.length) return;
  chrome.alarms.create(LINK_ALARM, { periodInMinutes: 0.5 });
  connectAll();
});
