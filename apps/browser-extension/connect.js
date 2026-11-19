// connect.html: the person approves (or denies) one Commonshell test run.
//
// URL: connect.html?relay=<ws url>&run=<test name>&nonce=<random>
// Nothing connects or attaches until Allow is clicked. Each run asks again.

import { checkRelay, checkNonce, checkRunName, isAllowedTabUrl } from "./policy.js";

const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const relay = params.get("relay");
const runName = params.get("run");
const nonce = params.get("nonce");

// Buttons stay disabled for a moment so a click meant for something else
// can't land on Allow as the page appears.
const ARM_DELAY_MS = 400;

function show(id) {
  for (const s of ["refused", "busy", "ask", "status"]) $(s).hidden = s !== id;
}

function refuse(reason) {
  $("refused-reason").textContent = `Refused: ${reason}.`;
  show("refused");
}

function status(text) {
  $("status-text").textContent = text;
  show("status");
}

async function start() {
  const err = checkRelay(relay) ?? checkNonce(nonce) ?? checkRunName(runName);
  if (err) return refuse(err);

  const res = await chrome.runtime.sendMessage({ type: "status" });
  if (res?.run) return showBusy(res.run);

  $("ask-title").textContent = `Commonshell wants to run the test "${runName}".`;
  $("ask-relay").textContent = `Runner: ${new URL(relay).host}`;
  await listTabs();
  show("ask");
  setTimeout(() => { armed = true; updateAllow(); }, ARM_DELAY_MS);
}

function showBusy(r) {
  $("busy-run").textContent = `"${r.run}"`;
  $("busy-tab").textContent = `${r.title || "(untitled)"} (${r.url})`;
  show("busy");
}

let armed = false;
let decided = false;

function selected() {
  return document.querySelector('input[name="tab"]:checked')?.value ?? null;
}

function updateAllow() {
  $("allow").disabled = !armed || decided || selected() == null;
  $("deny").disabled = decided;
}

async function listTabs() {
  const ul = $("tabs");
  ul.textContent = "";
  ul.append(tabItem("new", "New tab", "about:blank"));
  const tabs = await chrome.tabs.query({});
  for (const t of tabs) {
    const url = t.pendingUrl || t.url;
    if (!isAllowedTabUrl(url)) continue; // no chrome://, edge://, devtools://, chrome-extension:// ...
    ul.append(tabItem(String(t.id), t.title || "(untitled)", url));
  }
}

function tabItem(value, title, url) {
  const li = document.createElement("li");
  const label = document.createElement("label");
  const input = document.createElement("input");
  input.type = "radio";
  input.name = "tab";
  input.value = value;
  input.id = `tab-${value}`;
  input.addEventListener("change", updateAllow);
  const text = document.createElement("span");
  text.className = "t";
  const a = document.createElement("span");
  a.textContent = title;
  const b = document.createElement("span");
  b.className = "muted";
  b.textContent = url;
  text.append(a, b);
  label.append(input, text);
  li.append(label);
  return li;
}

$("allow").addEventListener("click", async () => {
  const tab = selected();
  if (!armed || decided || tab == null) return;
  decided = true;
  updateAllow();
  status("Connecting to Commonshell…");
  const res = await chrome.runtime.sendMessage({ type: "allow", relay, run: runName, nonce, tab });
  // On success the worker closes this tab; if it is still here, say what happened.
  if (res?.ok) status(`Running "${runName}". You can close this tab.`);
  else status(`Could not start: ${res?.error ?? "unknown error"}.`);
});

$("deny").addEventListener("click", async () => {
  if (decided) return;
  decided = true;
  updateAllow();
  await chrome.runtime.sendMessage({ type: "deny", relay, nonce });
  status("Denied. Nothing was connected. You can close this tab.");
});

$("busy-stop").addEventListener("click", async () => {
  $("busy-stop").disabled = true;
  await chrome.runtime.sendMessage({ type: "stop" });
  $("busy-stop").disabled = false;
  start();
});

start();
