// Commonshell Browser Link: service worker.
//
// It holds at most one run. A run starts only when the person clicks Allow on
// connect.html. Then the worker attaches chrome.debugger to the tab they chose,
// connects to the runner's loopback WebSocket and answers its calls. See
// PROTOCOL.md for the wire format.

import {
  PROTOCOL_VERSION,
  checkRelay,
  checkNonce,
  checkRunName,
  isAllowedTabUrl,
  isAllowedNavigateUrl,
  isAllowedCdpMethod,
} from "./policy.js";

const DEBUGGER_VERSION = "1.3";
const GROUP_TITLE = "Commonshell test";
const GROUP_COLOR = "purple";
const PING_MS = 20_000;
const KEEPALIVE_ALARM = "commonshell-keepalive";
const CONNECT_TIMEOUT_MS = 5_000;

// The active run, or null. Only one at a time.
let run = null;

// ---------------------------------------------------------------- startup

// A worker that starts with a run recorded in session storage was stopped
// mid-run (its socket died with it). Clean up; never reattach silently.
const cleanedUp = (async () => {
  const { activeRun } = await chrome.storage.session.get("activeRun");
  if (!activeRun) return;
  await chrome.debugger.detach({ tabId: activeRun.tab }).catch(() => {});
  await restoreGroup(activeRun.tab, activeRun.previousGroup, activeRun.group);
  await chrome.storage.session.remove("activeRun");
  await setBadge(false);
  await chrome.alarms.clear(KEEPALIVE_ALARM);
})();

// --------------------------------------------------------------- messages

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  // Only our own pages can reach this listener (no externally_connectable),
  // but check the sender anyway.
  if (sender.id !== chrome.runtime.id) return false;
  handlePageMessage(msg, sender).then(reply, (e) => reply({ ok: false, error: String(e?.message ?? e) }));
  return true;
});

async function handlePageMessage(msg, sender) {
  await cleanedUp;
  switch (msg?.type) {
    case "status":
      return { ok: true, run: run ? publicRun(run) : null };
    case "stop":
      if (run) await endRun("stopped_by_user");
      return { ok: true };
    case "allow":
      if (!fromConnectPage(sender)) return { ok: false, error: "allow must come from connect.html" };
      return await allow(msg, sender);
    case "deny":
      if (!fromConnectPage(sender)) return { ok: false, error: "deny must come from connect.html" };
      return await deny(msg);
    default:
      return { ok: false, error: "unknown message" };
  }
}

function fromConnectPage(sender) {
  const page = chrome.runtime.getURL("connect.html");
  return typeof sender.url === "string" && (sender.url === page || sender.url.startsWith(page + "?"));
}

function publicRun(r) {
  return { run: r.runName, tab: r.tab, url: r.url, title: r.title, relayPort: new URL(r.relay).port };
}

// ------------------------------------------------------------ allow / deny

async function allow(msg, sender) {
  const relayErr = checkRelay(msg.relay);
  if (relayErr) return { ok: false, error: relayErr };
  if (checkNonce(msg.nonce)) return { ok: false, error: checkNonce(msg.nonce) };
  if (checkRunName(msg.run)) return { ok: false, error: checkRunName(msg.run) };
  if (run) return { ok: false, error: "another test is already running" };

  // Claim the slot before the first await so two Allow clicks can't race.
  const r = {
    runName: msg.run,
    relay: msg.relay,
    nonce: msg.nonce,
    tab: null,
    url: "",
    title: "",
    ws: null,
    group: null,
    previousGroup: null,
    ending: false,
    pinger: null,
  };
  run = r;

  try {
    let tab;
    if (msg.tab === "new") {
      tab = await chrome.tabs.create({ url: "about:blank", active: true, windowId: sender.tab?.windowId });
    } else {
      tab = await chrome.tabs.get(Number(msg.tab));
      if (!isAllowedTabUrl(tab.pendingUrl || tab.url)) throw new Error("that tab shows a page Commonshell may not test");
    }
    r.tab = tab.id;
    r.url = tab.pendingUrl || tab.url || "about:blank";
    r.title = tab.title || "";

    await chrome.debugger.attach({ tabId: r.tab }, DEBUGGER_VERSION);
    r.attached = true;
    r.ws = await openSocket(r.relay);
    if (run !== r) throw new Error("run was stopped while connecting");

    r.ws.onmessage = (ev) => onSocketMessage(r, ev.data);
    r.ws.onclose = () => { if (run === r) endRun(null); };
    send(r, { type: "hello", version: PROTOCOL_VERSION, nonce: r.nonce, tab: r.tab, url: r.url });

    await markTab(r);
    await setBadge(true);
    r.pinger = setInterval(() => send(r, { type: "ping" }), PING_MS);
    await chrome.alarms.create(KEEPALIVE_ALARM, { periodInMinutes: 0.5 });
    await persist(r);

    chrome.tabs.update(r.tab, { active: true }).catch(() => {});
    if (sender.tab?.id != null) chrome.tabs.remove(sender.tab.id).catch(() => {});
    return { ok: true, run: publicRun(r) };
  } catch (e) {
    if (run === r) await endRun(null);
    return { ok: false, error: String(e?.message ?? e) };
  }
}

// Tell the runner no, so it doesn't wait for a timeout. Nothing is attached.
async function deny(msg) {
  if (checkRelay(msg.relay) || checkNonce(msg.nonce)) return { ok: true };
  try {
    const ws = await openSocket(msg.relay);
    ws.send(JSON.stringify({ type: "denied", version: PROTOCOL_VERSION, nonce: msg.nonce }));
    ws.close(1000, "denied");
  } catch {
    // The runner is gone; nothing to tell.
  }
  return { ok: true };
}

function openSocket(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    const timer = setTimeout(() => { ws.close(); reject(new Error("could not reach Commonshell (timeout)")); }, CONNECT_TIMEOUT_MS);
    ws.onopen = () => { clearTimeout(timer); resolve(ws); };
    ws.onerror = () => { clearTimeout(timer); reject(new Error("could not reach Commonshell")); };
  });
}

// ------------------------------------------------------------------- calls

function send(r, obj) {
  if (r.ws && r.ws.readyState === WebSocket.OPEN) r.ws.send(JSON.stringify(obj));
}

async function onSocketMessage(r, data) {
  if (run !== r || r.ending) return;
  let msg;
  try { msg = JSON.parse(data); } catch { return; }
  if (!msg || typeof msg !== "object" || msg.type !== "call") return; // pong and unknown frames are ignored
  const id = msg.id;
  if (typeof id !== "number") return;
  try {
    const value = await callAction(r, String(msg.action), msg.args ?? {});
    send(r, { type: "result", id, ok: true, value: value ?? null });
  } catch (e) {
    send(r, { type: "result", id, ok: false, error: String(e?.message ?? e) });
  }
  if (msg.action === "detach" && run === r) await endRun(null, "detach");
}

async function callAction(r, action, args) {
  const target = { tabId: r.tab };
  switch (action) {
    case "cdp": {
      const method = String(args.method ?? "");
      if (!isAllowedCdpMethod(method)) throw new Error(`not allowed: ${method}`);
      const params = args.params ?? {};
      if (method === "Page.navigate" && !isAllowedNavigateUrl(params.url)) throw new Error(`not allowed url: ${params.url}`);
      return await chrome.debugger.sendCommand(target, method, params);
    }
    case "navigate": {
      if (!isAllowedNavigateUrl(args.url)) throw new Error(`not allowed url: ${args.url}`);
      const res = await chrome.debugger.sendCommand(target, "Page.navigate", { url: args.url });
      if (res?.errorText) throw new Error(`navigation failed: ${res.errorText}`);
      return res;
    }
    case "screenshot": {
      const format = args.format === "jpeg" ? "jpeg" : "png";
      const params = { format };
      if (format === "jpeg" && Number.isFinite(args.quality)) params.quality = args.quality;
      const res = await chrome.debugger.sendCommand(target, "Page.captureScreenshot", params);
      return { format, data: res.data };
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

// ------------------------------------------------------------------ events

chrome.debugger.onEvent.addListener((source, method, params) => {
  if (run && !run.ending && source.tabId === run.tab && !source.sessionId) {
    send(run, { type: "cdp_event", method, params: params ?? {} });
  }
});

chrome.debugger.onDetach.addListener(async (source, reason) => {
  const r = run;
  if (!r || r.ending || source.tabId !== r.tab) return;
  r.attached = false;
  let why = reason; // "target_closed" or "canceled_by_user"
  const tab = await chrome.tabs.get(r.tab).catch(() => null);
  if (!tab) why = "tab_closed";
  else if (!isAllowedTabUrl(tab.pendingUrl || tab.url)) why = "forbidden_url";
  if (run === r) await endRun(why);
});

chrome.tabs.onRemoved.addListener((tabId) => {
  if (run && !run.ending && tabId === run.tab) {
    run.attached = false;
    endRun("tab_closed");
  }
});

chrome.tabs.onUpdated.addListener((tabId, change, tab) => {
  const r = run;
  if (!r || r.ending || tabId !== r.tab) return;
  const url = change.url ?? tab.pendingUrl;
  if (url && !isAllowedTabUrl(url)) {
    endRun("forbidden_url");
    return;
  }
  if (change.url) r.url = change.url;
  if (change.title) r.title = change.title;
  if (change.url || change.title) persist(r);
});

chrome.alarms.onAlarm.addListener((alarm) => {
  // Waking the worker every 30 s is the keepalive; the ping frame keeps the
  // socket busy too, which is what Chrome counts as activity.
  if (alarm.name === KEEPALIVE_ALARM) {
    if (run) send(run, { type: "ping" });
    else chrome.alarms.clear(KEEPALIVE_ALARM);
  }
});

// ------------------------------------------------------------------ ending

// End the run: tell the runner why (unless `reason` is null), detach the
// debugger, give the tab back and close the socket. Idempotent.
async function endRun(reason, closeNote) {
  const r = run;
  if (!r || r.ending) return;
  r.ending = true;
  if (reason) send(r, { type: "detached", reason });
  clearInterval(r.pinger);
  if (r.ws) {
    r.ws.onclose = null;
    try { r.ws.close(1000, closeNote ?? reason ?? "closed"); } catch {}
  }
  if (r.tab != null && r.attached !== false) await chrome.debugger.detach({ tabId: r.tab }).catch(() => {});
  if (r.tab != null) await restoreGroup(r.tab, r.previousGroup, r.group);
  run = null;
  await chrome.storage.session.remove("activeRun");
  await chrome.alarms.clear(KEEPALIVE_ALARM);
  await setBadge(false);
}

// ------------------------------------------------------------- tab marking

async function markTab(r) {
  try {
    const tab = await chrome.tabs.get(r.tab);
    if (tab.groupId != null && tab.groupId !== chrome.tabGroups.TAB_GROUP_ID_NONE) r.previousGroup = tab.groupId;
    r.group = await chrome.tabs.group({ tabIds: [r.tab] });
    await chrome.tabGroups.update(r.group, { title: GROUP_TITLE, color: GROUP_COLOR });
  } catch {
    // Grouping is a courtesy (it fails in some window types); the badge still shows.
  }
}

async function restoreGroup(tabId, previousGroup, ourGroup) {
  if (ourGroup == null) return;
  try {
    const tab = await chrome.tabs.get(tabId);
    if (tab.groupId !== ourGroup) return;
    if (previousGroup != null) {
      const still = await chrome.tabGroups.get(previousGroup).catch(() => null);
      if (still) { await chrome.tabs.group({ groupId: previousGroup, tabIds: [tabId] }); return; }
    }
    await chrome.tabs.ungroup([tabId]);
  } catch {
    // Tab is gone.
  }
}

async function setBadge(on) {
  await chrome.action.setBadgeText({ text: on ? "TEST" : "" });
  if (on) await chrome.action.setBadgeBackgroundColor({ color: "#7c3aed" });
  await chrome.action.setTitle({ title: on ? "Commonshell is running a test" : "Commonshell Browser Link" });
}

async function persist(r) {
  await chrome.storage.session.set({
    activeRun: { runName: r.runName, tab: r.tab, url: r.url, title: r.title, group: r.group, previousGroup: r.previousGroup },
  });
}
