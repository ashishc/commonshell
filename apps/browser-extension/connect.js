// connect.html?nonce=…: the person allows (or denies) one test run that a connected agent asked for.

import { isAllowedPage } from "./policy.js";

const $ = (id) => document.getElementById(id);
const nonce = new URLSearchParams(location.search).get("nonce");
let armed = false;
let decided = false;

function say(text) {
  $("ask").hidden = true;
  $("message").hidden = false;
  $("message").textContent = text;
}

function picked() {
  return document.querySelector('input[name="tab"]:checked')?.value ?? null;
}

function update() {
  $("allow").disabled = !armed || decided || picked() == null;
  $("deny").disabled = decided;
}

function tabItem(value, title, url) {
  const li = document.createElement("li");
  li.innerHTML = `<label><input type="radio" name="tab"><span class="t"><span></span><span class="muted"></span></span></label>`;
  const input = li.querySelector("input");
  input.value = value;
  input.id = `tab-${value}`;
  input.addEventListener("change", update);
  li.querySelector(".t > span").textContent = title;
  li.querySelector(".muted").textContent = url;
  return li;
}

async function start() {
  const ask = await chrome.runtime.sendMessage({ type: "ask", nonce });
  if (!ask?.ok) return say(`Refused: ${ask?.error}. Nothing was connected.`);
  if (ask.busy) return say(`A test is already running ("${ask.busy}"). Stop it from the toolbar icon, then run the new one again.`);
  const settings = { fullAccess: false, domains: [], ...ask.settings };
  $("ask-title").textContent = `"${ask.from}" wants to run "${ask.run}" in this browser.`;
  $("tabs").append(tabItem("new", "New tab", "about:blank"));
  for (const t of await chrome.tabs.query({})) {
    const url = t.pendingUrl || t.url;
    if (isAllowedPage(url, settings)) $("tabs").append(tabItem(String(t.id), t.title || "(untitled)", url));
  }
  if (settings.fullAccess) $("full").hidden = false;
  if (settings.domains.length) {
    $("sites").hidden = false;
    $("sites").textContent = `Only these sites: ${settings.domains.join(", ")}.`;
  }
  $("ask").hidden = false;
  // A click meant for something else can't land on Allow as the page appears.
  setTimeout(() => { armed = true; update(); }, 400);
}

$("allow").addEventListener("click", async () => {
  if (!armed || decided || picked() == null) return;
  decided = true;
  update();
  const res = await chrome.runtime.sendMessage({ type: "allow", nonce, tab: picked() });
  if (!res?.ok) say(`Could not start: ${res?.error}.`); // on success this tab closes
});

$("deny").addEventListener("click", async () => {
  if (decided) return;
  decided = true;
  await chrome.runtime.sendMessage({ type: "deny", nonce });
  say("Denied. Nothing was connected. You can close this tab.");
});

start();
