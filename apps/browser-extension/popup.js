// Toolbar popup: this browser's connection code, how agents connect, and Stop.

import { TOOLS, PROMPT } from "./tools.js";
import { toSide } from "./recorder.js";

const $ = (id) => document.getElementById(id);
// A background worker from before an update doesn't know newer messages:
// restart the extension so this popup and the worker are the same version.
const send = (msg) => chrome.runtime.sendMessage(msg).catch((e) => ({ ok: false, error: String(e) })).then((res) => {
  if (res?.ok === false && res.error === "unknown message") {
    $("copied").textContent = "Browser Link was updated: restarting it. Open it again in a moment.";
    setTimeout(() => chrome.runtime.reload(), 800);
  }
  return res;
});
let shown = null;

let prompt = "";
let accessShown = false;
let lastRec = null;

const describe = (c) => [c.command, c.target, c.value].filter(Boolean).join("  ");

// Re-draw a list only when it changed, so scrolling isn't reset every 2 s.
function list(el, items, key) {
  const k = JSON.stringify(key);
  if (el.dataset.key === k) return;
  el.dataset.key = k;
  el.replaceChildren(...items.map(({ text, cls, err }) => {
    const li = document.createElement("li");
    li.textContent = text;
    if (cls) li.className = cls;
    if (err) { const e = document.createElement("span"); e.className = "err"; e.textContent = err; li.append(e); }
    return li;
  }));
  el.querySelector(".running")?.scrollIntoView({ block: "nearest" });
}

function setup(code) {
  prompt = PROMPT.replace("{code}", code);
  $("prompt").textContent = PROMPT.replace("{code}", `${code.slice(0, 14)}…`); // Copy has it whole
  $("setup-claude").textContent = `claude mcp add commonshell-browser -e COMMONSHELL_BROWSER_CODE=${code} -- npx -y commonshell-browser-mcp`;
  $("setup-json").textContent = JSON.stringify({
    mcpServers: { "commonshell-browser": { command: "npx", args: ["-y", "commonshell-browser-mcp"], env: { COMMONSHELL_BROWSER_CODE: code } } },
  }, null, 2);
}

async function render() {
  const s = await send({ type: "status" });
  $("active").hidden = !s?.run;
  if (s?.run) {
    $("run").textContent = `"${s.run.run}"`;
    $("run-from").textContent = s.run.from;
  }
  const side = s?.side;
  $("side").hidden = !side;
  if (side) {
    $("side-name").textContent = `"${side.name}"`;
    const done = side.steps.filter((c) => c.state === "ok" || c.state === "fail").length;
    $("side-result").textContent = side.passed === true ? "· passed" : side.passed === false ? "· failed" : s.run ? `· step ${Math.min(done + 1, side.steps.length)} of ${side.steps.length}` : "· stopped";
    list($("side-steps"), side.steps.map((c) => ({ text: describe(c), cls: c.state, err: c.state === "fail" ? c.error : null })), side.steps.map((c) => c.state));
  }
  const u = s?.usage;
  if (u) $("usage").textContent = `· ${u.sessions} session${u.sessions === 1 ? "" : "s"}, ${u.tests} test${u.tests === 1 ? "" : "s"} run here (${u.passed} passed)`;
  const rec = s?.rec ?? { on: false, steps: [] };
  lastRec = rec;
  $("record").textContent = rec.on ? "■ Stop recording" : "● Record";
  $("record").classList.toggle("on", rec.on);
  $("recorded").hidden = !rec.on && !rec.steps.length;
  $("rec-count").textContent = rec.on ? `· recording ${rec.steps.length}` : `· ${rec.steps.length}`;
  $("rec-clear").disabled = rec.on;
  list($("rec-steps"), rec.steps.map((c) => ({ text: describe(c) })), rec.steps);
  status(s);
  const agents = s?.agents ?? [];
  $("agents").hidden = !agents.length;
  $("agents").textContent = "Connected: " + agents.map((a) => `${a.client} from ${a.devices} device${a.devices > 1 ? "s" : ""}`).join(", ");
  if (s?.settings && !accessShown) {
    accessShown = true;
    $("full-access").checked = s.settings.fullAccess;
    $("headless").checked = s.settings.showRuns === false;
    $("share-usage").checked = s.settings.shareUsage === true;
    $("domains").value = s.settings.domains.join(", ");
  }
  if (s?.connection) showConnection(s.connection);
  $("relay-now").textContent = relayOf(s?.code) ?? "…";
  if (s?.code && s.code !== shown) {
    shown = s.code;
    $("code").value = s.code;
    setup(s.code);
  }
  renderRelay(s?.relay);
}

// The relay in a connection code, e.g. https://use1-1.relay.n0.iroh.link (public).
function relayOf(code) {
  try {
    const j = JSON.parse(atob(code.slice(5).replace(/-/g, "+").replace(/_/g, "/")));
    const url = j.addr.addrs.find((a) => a.Relay)?.Relay?.replace(/\.?\/$/, "");
    return url && (/\.iroh\.(link|network)$/.test(new URL(url).hostname.replace(/\.$/, "")) ? `${url} (public, n0)` : url);
  } catch { return null; }
}

async function copy(text, what) {
  await navigator.clipboard.writeText(text);
  $("copied").textContent = `Copied ${what}.`;
  setTimeout(() => { $("copied").textContent = ""; }, 2000);
}

$("copy-prompt").addEventListener("click", () => prompt && copy(prompt, "the prompt"));
$("copy-code").addEventListener("click", () => shown && copy(shown, "the connection code"));
for (const b of document.querySelectorAll("[data-copy]")) {
  b.addEventListener("click", () => copy($(b.dataset.copy).textContent, "the setup"));
}
$("new-code").addEventListener("click", async () => {
  $("new-code").disabled = true;
  const res = await send({ type: "new-code" });
  $("new-code").disabled = false;
  $("copied").textContent = res?.ok ? "New code made. Old codes no longer connect." : `Could not: ${res?.error}`;
  render();
});
async function saveAccess() {
  const res = await send({ type: "settings", showRuns: !$("headless").checked, shareUsage: $("share-usage").checked, fullAccess: $("full-access").checked, domains: $("domains").value });
  if (!res?.ok) { $("copied").textContent = `Could not save: ${res?.error}`; return; }
  $("full-access").checked = res.settings.fullAccess;
  $("headless").checked = !res.settings.showRuns;
  $("share-usage").checked = res.settings.shareUsage;
  $("domains").value = res.settings.domains.join(", ");
  const sites = res.settings.domains.length ? res.settings.domains.join(", ") : "any site";
  $("copied").textContent = `Saved: ${res.settings.showRuns ? "tab shown" : "headless"}, ${res.settings.fullAccess ? "full access" : "safe commands only"}, ${sites}.`;
}
$("full-access").addEventListener("change", saveAccess);
$("headless").addEventListener("change", saveAccess);
$("share-usage").addEventListener("change", saveAccess);
$("save-access").addEventListener("click", saveAccess);
$("domains").addEventListener("keydown", (e) => { if (e.key === "Enter") saveAccess(); });
$("stop").addEventListener("click", async () => { await send({ type: "stop" }); render(); });
$("record").addEventListener("click", async () => {
  const res = await send({ type: lastRec?.on ? "record-stop" : "record-start" });
  if (!res?.ok) $("copied").textContent = `Could not record: ${res?.error}`;
  render();
});
// Tabs: Connect | Access | About.
const TABS = ["connect", "access", "about"];
for (const t of TABS) {
  $(`tab-${t}`).addEventListener("click", () => {
    for (const u of TABS) { $(`tab-${u}`).setAttribute("aria-selected", String(u === t)); $(`pane-${u}`).hidden = u !== t; }
  });
}

// ------------------------------------------------- where the agent runs

let conn = null; // { mode, myRelay } as saved
let picked = null; // "custom" picked, its URL not given yet
let busy = false;

function showConnection(c) {
  conn = c;
  const mode = picked ?? c.mode;
  for (const r of document.querySelectorAll('input[name="mode"]')) { r.checked = r.value === mode; r.disabled = busy; }
  for (const m of document.querySelectorAll(".mode-more")) m.hidden = m.dataset.for !== mode;
  if (document.activeElement !== $("relay-url") && !$("relay-url").dataset.edited) $("relay-url").value = c.myRelay;
  $("relay-remove").hidden = !c.myRelay;
  $("relay-saved").textContent = c.myRelay ? (c.mode === "custom" ? "In use." : "Saved; not in use.") : "";
  $("relay-save").disabled = busy;
}

// The header chip and, when something needs doing, a note under the choices.
function status(s) {
  const mode = s?.connection?.mode;
  const n = s?.agents?.length ?? 0;
  let chip, text, note = null, act = null;
  if (!s || s.state === "starting") [chip, text] = ["wait", "Starting…"];
  else if (s.state === "offline") { [chip, text] = ["bad", "Not connected"]; note = ["bad", s.error ?? "Couldn't start."]; }
  else if (s.relayUp) [chip, text] = ["ok", n ? `${n} agent${n > 1 ? "s" : ""} connected` : "Ready"];
  else if (mode === "local") {
    [chip, text] = ["wait", "Waiting for cs relay"];
  } else if (mode === "remote") {
    [chip, text] = s.tunnel?.state === "error" || s.tunnel?.state === "no-helper" ? ["bad", "Tunnel down"] : ["wait", s.tunnel?.state === "off" ? "Not connected" : "Connecting…"];
  } else if (mode === "custom") {
    [chip, text] = ["bad", "Relay not answering"];
    note = ["bad", `Your relay ${s.connection.myRelay} isn't answering, so agents can't reach this browser.`];
    act = ["Use the public relay", () => choose("public")];
  } else [chip, text] = ["wait", "Connecting…"];
  showTunnel(s?.tunnel);
  $("chip").className = `chip ${chip}`;
  $("chip-text").textContent = text;
  $("notice").hidden = !note;
  if (note) {
    $("notice").className = `notice ${note[0]}`;
    $("notice-text").textContent = note[1];
    $("notice-act").hidden = !act;
    if (act) { $("notice-act").textContent = act[0]; $("notice-act").onclick = act[1]; }
  }
}

async function choose(mode, myRelay) {
  busy = true;
  picked = null;
  showConnection({ ...conn, mode });
  const res = await send({ type: "connection", mode, ...(myRelay !== undefined ? { myRelay } : {}) });
  busy = false;
  delete $("relay-url").dataset.edited;
  const label = { local: "this computer only", remote: "this computer over SSH", public: "the public relay", custom: "your relay" }[mode];
  $("copied").textContent = res?.ok ? `Using ${label}. Give agents the new connection code.` : `Could not: ${res?.error}`;
  setTimeout(() => { $("copied").textContent = ""; }, 4000);
  render();
}

for (const r of document.querySelectorAll('input[name="mode"]')) {
  r.addEventListener("change", () => {
    if (r.value === "custom" && !conn?.myRelay) { picked = "custom"; showConnection(conn); $("relay-url").focus(); return; }
    choose(r.value);
  });
}
$("relay-url").addEventListener("input", () => { $("relay-url").dataset.edited = "1"; });
const useRelay = () => {
  const url = $("relay-url").value.trim();
  if (!url) { $("relay-url").focus(); $("copied").textContent = "Put in your relay's URL, e.g. https://relay.example.com"; return; }
  choose("custom", url);
};
$("relay-save").addEventListener("click", useRelay);
$("relay-url").addEventListener("keydown", (e) => { if (e.key === "Enter") useRelay(); });
$("relay-help").addEventListener("click", () => { $("tab-about").click(); $("host-relay").scrollIntoView(); });
$("relay-remove").addEventListener("click", () => choose(conn?.mode === "custom" ? "public" : conn?.mode ?? "public", ""));

// Over SSH → Connect: the Commonshell helper opens the tunnel.
let tunnelNow = null;
function showTunnel(t) {
  if (!t) return;
  tunnelNow = t;
  const on = ["connecting", "up", "retrying"].includes(t.state);
  $("tunnel-go").textContent = on ? "Disconnect" : "Connect";
  $("tunnel-go").classList.toggle("primary", !on);
  $("tunnel-setup").hidden = t.state !== "no-helper";
  $("tunnel-state").className = t.state === "up" ? "ok-text" : t.state === "error" || t.state === "no-helper" ? "err-text" : "muted";
  $("tunnel-state").textContent = {
    off: "",
    connecting: `Opening the tunnel to ${t.host}…`,
    up: `Tunnel open: agents on ${t.host} can use this browser.`,
    retrying: `Connection to ${t.host} dropped; trying again…${t.error ? ` (${t.error})` : ""}`,
    error: `Couldn't open the tunnel: ${t.error ?? "unknown error"}`,
    "no-helper": "The Commonshell helper isn't set up on this computer.",
  }[t.state] ?? "";
}
$("tunnel-go").addEventListener("click", async () => {
  const on = ["connecting", "up", "retrying"].includes(tunnelNow?.state);
  const host = $("ssh-host").value.trim();
  if (!on && !host) { $("ssh-host").focus(); return; }
  const res = await send(on ? { type: "tunnel-stop" } : { type: "tunnel-start", host });
  if (!res?.ok) $("tunnel-state").textContent = `Could not: ${res?.error}`;
  else showTunnel(res.tunnel);
  render();
});
$("ssh-host").addEventListener("keydown", (e) => { if (e.key === "Enter") $("tunnel-go").click(); });

// Over SSH: the host is remembered, and the command names it.
const sshCmd = (h) => `ssh -R 127.0.0.1:3340:127.0.0.1:3340 ${h || "<host>"}`;
chrome.storage.local.get("sshHost").then(({ sshHost = "" }) => { $("ssh-host").value = sshHost; $("ssh-cmd").textContent = sshCmd(sshHost); });
$("ssh-host").addEventListener("input", () => {
  const h = $("ssh-host").value.trim().replace(/[^\w.@:-]/g, "");
  $("ssh-cmd").textContent = sshCmd(h);
  chrome.storage.local.set({ sshHost: h });
});

const openEditor = (src) => send({ type: "editor", src }).then(() => window.close());
$("edit-side").addEventListener("click", () => openEditor("run"));
$("side-steps").addEventListener("click", () => openEditor("run"));
$("rec-edit").addEventListener("click", () => openEditor("recording"));
$("rec-steps").addEventListener("click", () => openEditor("recording"));
$("rec-clear").addEventListener("click", async () => { await send({ type: "record-clear" }); render(); });
$("rec-copy").addEventListener("click", () => lastRec && copy(JSON.stringify(toSide(lastRec), null, 2), "the steps as a .side test"));

for (const [name, what] of TOOLS) {
  const li = document.createElement("li");
  li.innerHTML = "<code></code> <span></span>";
  li.children[0].textContent = name;
  li.children[1].textContent = what;
  $("tools").append(li);
}

render();
setInterval(render, 2000);
