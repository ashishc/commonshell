// Toolbar popup: this browser's connection code, how agents connect, and Stop.

import { TOOLS, TASKS, promptFor } from "./tools.js";
import { buildBundle } from "./bundle.js";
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
let settingsShown = false;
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

// The prompt for the picked task; the draft lasts until Chrome closes (the
// popup closes on any click outside it).
function showPrompt() {
  const task = $("task").value, what = $("what").value;
  $("what").placeholder = TASKS[task].hint;
  if (!shown) return;
  prompt = promptFor(shown, task, what);
  $("prompt").textContent = promptFor(`${shown.slice(0, 14)}…`, task, what); // Copy has it whole
}

function setup(code) {
  showPrompt();
  $("client-mcp").textContent = `claude mcp add commonshell-browser -e COMMONSHELL_BROWSER_CODE=${code} -- node ~/Downloads/commonshell-browser.mjs --mcp`;
  $("client-js").textContent = [
    `import { mcp } from "./commonshell-browser.mjs";  // Download above`,
    `const b = await mcp("${code}");`,
    `console.log(await b.tools());  // the MCP tools and their inputs`,
    `await b.call("browser_start", { name: "My script" });`,
    `await b.call("browser_navigate", { url: "https://example.com/" });`,
    `console.log(await b.call("browser_snapshot"));`,
    `await b.call("browser_stop");`,
    `b.close();`,
    ``,
    `// Or straight to the tab:`,
    `import { connect } from "./commonshell-browser.mjs";`,
    `const browser = await connect("${code}");`,
    `const tab = await browser.start("My script");`,
    `await tab.navigate("https://example.com/");`,
    `console.log(await tab.evaluate("document.title"));`,
    `await tab.stop();`,
    `browser.close();`,
  ].join("\n");
  $("client-py").textContent = [
    `from commonshell_browser import BrowserLink`,
    ``,
    `with BrowserLink("${code}") as browser:`,
    `    browser.start("My script")`,
    `    browser.navigate("https://example.com/")`,
    `    print(browser.evaluate("document.title"))`,
    `    browser.stop()`,
  ].join("\n");
}

async function render() {
  const s = await send({ type: "status" });
  $("active").hidden = !s?.run;
  if (s?.run) {
    $("run").textContent = `"${s.run.run}"`;
    $("run-from").textContent = `${s.run.from}${s.run.here === true ? " (this computer)" : s.run.here === false ? ` (remote${s.run.machine ? `: ${s.run.machine}` : ""})` : ""}`;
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
  const tried = s?.tried?.steps ?? [];
  lastTried = tried;
  $("tried").hidden = !tried.length;
  showCommands(tried.length + (side ? side.steps.filter((c) => c.state !== "waiting").length : 0));
  const good = tried.filter((c) => c.ok).length;
  $("tried-count").textContent = `· ${tried.length}${good < tried.length ? ` (${tried.length - good} failed)` : ""}`;
  $("tried-copy").disabled = !good;
  list($("tried-steps"), tried.map((c) => ({ text: describe(c), cls: c.ok ? "ok" : "fail", err: c.ok ? null : c.error })), tried.map((c) => c.at));
  if (s) $("enabled").checked = s.enabled !== false;
  status(s);
  const agents = s?.agents ?? [];
  $("agents").hidden = !agents.length;
  const head = document.createElement("h2");
  head.textContent = `Connected · ${agents.length} ${agents.length === 1 ? "client" : "clients"}`;
  const hint = document.createElement("p");
  hint.className = "muted";
  hint.textContent = "IPs are as each client reports them (the link itself only knows its key). Remove keeps it out until New; New on Agent locks every client out.";
  $("agents").replaceChildren(head, ...agents.map((a) => {
    const row = document.createElement("div");
    row.className = "agent";
    const tag = document.createElement("span");
    tag.className = `where ${a.here ? "here" : "remote"}`;
    tag.textContent = a.here ? "This computer" : "Remote machine";
    const who = document.createElement("span");
    who.className = "who";
    who.textContent = ` ${a.client}${a.machine ? ` on ${a.machine}` : ""}`;
    const ip = document.createElement("span");
    ip.className = "ip muted";
    ip.textContent = a.ips?.length ? a.ips.join(", ") : "IP not reported";
    ip.title = `key ${a.peer}…`;
    const rm = document.createElement("button");
    rm.className = "link danger remove";
    rm.textContent = "Remove";
    rm.dataset.id = a.id;
    rm.addEventListener("click", async () => {
      rm.disabled = true;
      await send({ type: "remove-agent", id: a.id });
      $("copied").textContent = `Removed ${a.client}. It stays out until you press New on Agent.`;
      setTimeout(() => { $("copied").textContent = ""; }, 4000);
      render();
    });
    row.append(tag, who, ip, rm);
    return row;
  }), hint);
  if (s?.settings && !settingsShown) {
    settingsShown = true;
    $("headless").checked = s.settings.showRuns === false;
    $("share-usage").checked = s.settings.shareUsage === true;
  }
  if (s?.connection) showConnection(s.connection);
  $("relay-now").textContent = relayOf(s?.code) ?? "…";
  if (s?.code && s.code !== shown) {
    shown = s.code;
    $("code").value = s.code;
    $("code-connect").value = s.code;
    setup(s.code);
  }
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

for (const [id, t] of Object.entries(TASKS)) $("task").add(new Option(t.label, id));
chrome.storage.session.get("ask").then(({ ask }) => {
  if (ask && TASKS[ask.task]) { $("task").value = ask.task; $("what").value = ask.what; }
  showPrompt();
});
for (const id of ["task", "what"]) {
  $(id).addEventListener("input", () => { showPrompt(); chrome.storage.session.set({ ask: { task: $("task").value, what: $("what").value } }); });
}
$("copy-prompt").addEventListener("click", () => prompt && copy(prompt, "the prompt"));
$("get-bundle").addEventListener("click", async () => {
  const b = $("get-bundle");
  b.disabled = true;
  try {
    const text = await buildBundle(undefined, chrome.runtime.getManifest().version);
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([text], { type: "text/javascript" }));
    a.download = "commonshell-browser.mjs";
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 60_000);
    $("copied").textContent = "Saved commonshell-browser.mjs to your downloads.";
  } catch (e) {
    $("copied").textContent = `Could not: ${e?.message ?? e}`;
  } finally {
    b.disabled = false;
    setTimeout(() => { $("copied").textContent = ""; }, 4000);
  }
});
$("copy-code").addEventListener("click", () => shown && copy(shown, "the connection code"));
$("copy-code-connect").addEventListener("click", () => shown && copy(shown, "the connection code"));
$("to-agent").addEventListener("click", () => $("tab-agent").click());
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
async function saveSettings(e) {
  const res = await send({ type: "settings", showRuns: !$("headless").checked, shareUsage: $("share-usage").checked });
  if (!res?.ok) { $("copied").textContent = `Could not save: ${res?.error}`; return; }
  $("headless").checked = !res.settings.showRuns;
  $("share-usage").checked = res.settings.shareUsage === true;
  $("copied").textContent = e?.target?.id === "share-usage"
    ? (res.settings.shareUsage ? "Saved: sharing anonymous usage counts." : "Saved: usage counts stay on this computer.")
    : (res.settings.showRuns ? "Saved: the test tab is shown." : "Saved: tests run in a background tab.");
}
$("headless").addEventListener("change", saveSettings);
$("share-usage").addEventListener("change", saveSettings);
$("show-tab").addEventListener("click", async () => {
  const res = await send({ type: "show-tab" });
  if (res?.ok) window.close(); else $("copied").textContent = `Could not: ${res?.error}`;
});
$("stop").addEventListener("click", async () => { await send({ type: "stop" }); render(); });
$("record").addEventListener("click", async () => {
  const res = await send({ type: lastRec?.on ? "record-stop" : "record-start" });
  if (!res?.ok) $("copied").textContent = `Could not record: ${res?.error}`;
  render();
});
// Tabs: Connect | Agent | Commands | About. Commands is there once an agent or
// a test has run one.
const TABS = ["connect", "agent", "commands", "about"];
function openTab(t) {
  for (const u of TABS) { $(`tab-${u}`).setAttribute("aria-selected", String(u === t)); $(`pane-${u}`).hidden = u !== t; }
}
for (const t of TABS) $(`tab-${t}`).addEventListener("click", () => openTab(t));
function showCommands(n) {
  $("tab-commands").hidden = !n;
  $("commands-count").textContent = n || "";
  if (!n && !$("pane-commands").hidden) openTab("connect"); // cleared while open
}

// ------------------------------------------------- where the agent runs

let conn = null; // { mode, myRelay } as saved
let busy = false;
let relayPicked = null;
let relayOpen = false;

function showConnection(c) {
  conn = c;
  // Two choices: This computer (local), Over relay (the public one, or yours).
  // "Over relay" clicked but no relay picked yet (relayOpen): show the choices only.
  const mode = c.mode === "local" && !relayOpen ? "local" : "relay";
  for (const r of document.querySelectorAll('input[name="mode"]')) { r.checked = r.value === mode; r.disabled = busy; }
  for (const m of document.querySelectorAll(".mode-more")) m.hidden = m.dataset.for !== mode;
  // Over relay: the public one, or yours (picked: "My relay" clicked, no URL yet).
  const which = relayPicked ?? (c.mode === "custom" ? "custom" : c.mode === "public" ? "public" : null);
  for (const r of document.querySelectorAll('input[name="relay"]')) { r.checked = mode === "relay" && r.value === which; r.disabled = busy; }
  $("my-relay").hidden = which !== "custom";
  if (document.activeElement !== $("relay-url") && !$("relay-url").dataset.edited) $("relay-url").value = c.myRelay;
  $("relay-remove").hidden = !c.myRelay;
  $("relay-saved").textContent = c.mode === "custom" ? "In use." : c.myRelay ? "Saved; not in use." : "";
  $("relay-save").disabled = busy;
}

// The header chip and, when something needs doing, a note under the choices.
function status(s) {
  const mode = s?.connection?.mode;
  const n = s?.agents?.length ?? 0;
  let chip, text, note = null, act = null;
  if (s?.state === "off") { [chip, text] = ["", "Off"]; note = ["", "Browser Link is off: agents can't connect and nothing goes to a relay."]; act = ["Turn on", () => setEnabled(true)]; }
  else if (!s || s.state === "starting") [chip, text] = ["wait", "Starting…"];
  else if (s.state === "offline") { [chip, text] = ["bad", "Not connected"]; note = ["bad", s.error ?? "Couldn't start."]; }
  else if (s.relayUp) [chip, text] = ["ok", n ? `${n} agent${n > 1 ? "s" : ""} connected` : "Ready"];
  else if (mode === "local") {
    [chip, text] = ["wait", "Waiting for Commonshell"];
    note = ["", "Agents can't connect yet. Open the Commonshell app on this computer, or run cs relay in a terminal and leave it open. This turns to Ready by itself."];
    act = ["Copy command", () => copy("cs relay", "the command")];
  } else if (mode === "custom") {
    [chip, text] = ["bad", "Relay not answering"];
    note = ["bad", `Your relay ${s.connection.myRelay} isn't answering, so agents can't reach this browser.`];
    act = ["Use this computer only", () => choose("local")];
  } else [chip, text] = ["wait", "Connecting…"];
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
  showConnection({ ...conn, mode });
  const res = await send({ type: "connection", mode, ...(myRelay !== undefined ? { myRelay } : {}) });
  busy = false;
  delete $("relay-url").dataset.edited;
  relayPicked = null;
  relayOpen = false;
  const label = { local: "this computer only", public: "the public relay", custom: "your relay" }[mode];
  $("copied").textContent = res?.ok ? `Using ${label}. Give agents the new connection code.` : `Could not: ${res?.error}`;
  setTimeout(() => { $("copied").textContent = ""; }, 4000);
  render();
}

for (const r of document.querySelectorAll('input[name="mode"]')) {
  r.addEventListener("change", () => {
    if (r.value === "local") { relayOpen = false; relayPicked = null; choose("local"); return; }
    relayOpen = true; showConnection(conn); // the person picks the relay next
  });
}
for (const r of document.querySelectorAll('input[name="relay"]')) {
  r.addEventListener("change", () => {
    if (r.value === "public") { relayPicked = null; choose("public"); return; }
    if (conn?.myRelay) { relayPicked = null; choose("custom"); return; }
    relayPicked = "custom"; showConnection(conn); $("relay-url").focus();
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
$("relay-remove").addEventListener("click", () => choose(conn?.mode === "custom" ? "public" : conn?.mode ?? "local", ""));

const openEditor = (src) => send({ type: "editor", src }).then(() => window.close());
$("edit-side").addEventListener("click", () => openEditor("run"));
$("side-steps").addEventListener("click", () => openEditor("run"));
$("rec-edit").addEventListener("click", () => openEditor("recording"));
$("rec-steps").addEventListener("click", () => openEditor("recording"));
$("rec-clear").addEventListener("click", async () => { await send({ type: "record-clear" }); render(); });
$("rec-copy").addEventListener("click", () => lastRec && copy(JSON.stringify(toSide(lastRec), null, 2), "the steps as a .side test"));

let lastTried = [];
async function setEnabled(on) {
  $("enabled").checked = on;
  await send({ type: "enabled", on });
  render();
}
$("enabled").addEventListener("change", (e) => setEnabled(e.target.checked));
$("tried-clear").addEventListener("click", async () => { await send({ type: "tried-clear" }); render(); });
// Only the commands that worked; the URL of the first one's page starts the test.
$("tried-copy").addEventListener("click", () => {
  const ok = lastTried.filter((c) => c.ok);
  if (!ok.length) return;
  const steps = ok.filter((c, i) => !(i === 0 && c.command === "open")).map(({ command, target, value }) => ({ command, target, value }));
  const url = ok[0].command === "open" ? new URL(ok[0].target, ok[0].url || undefined).href : ok[0].url;
  copy(JSON.stringify(toSide({ url, steps }, "Agent"), null, 2), "the agent's commands as a .side test");
});

for (const [name, what] of TOOLS) {
  const li = document.createElement("li");
  li.innerHTML = "<code></code> <span></span>";
  li.children[0].textContent = name;
  li.children[1].textContent = what;
  $("tools").append(li);
}

render();
setInterval(render, 2000);
