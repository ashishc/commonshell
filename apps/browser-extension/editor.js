// The test editor: a .side test's steps as an editable table.
//
//   editor.html?src=run        the test Commonshell is running (live, then editable)
//   editor.html?src=recording  what the person recorded (edits go to the agent)
//
// Edits are kept in chrome.storage.local, so closing the tab loses nothing.

import { toSide } from "./recorder.js";

const $ = (id) => document.getElementById(id);
const send = (msg) => chrome.runtime.sendMessage(msg).catch((e) => ({ ok: false, error: String(e) }));
const src = new URLSearchParams(location.search).get("src") === "recording" ? "recording" : "run";
const DRAFT = `editor:${src}`;

// Selenium IDE commands Commonshell runs, for the Command field's suggestions.
const COMMANDS = ["open", "click", "type", "sendKeys", "select", "check", "uncheck", "doubleClick", "mouseOver",
  "assertText", "assertTitle", "assertElementPresent", "assertElementNotPresent", "assertValue", "assertChecked",
  "verifyText", "verifyTitle", "verifyElementPresent", "waitForElementPresent", "waitForElementVisible",
  "waitForText", "pause", "store", "storeText", "echo", "executeScript", "runScript", "setWindowSize", "submit"];
$("commands").append(...COMMANDS.map((c) => Object.assign(document.createElement("option"), { value: c })));

let doc = { name: "", url: "", steps: [] }; // steps: {command, target, value, state?, error?}
let locked = false; // a run or recording is in progress: watch, don't edit
let dirty = false; // the person changed something since it came from the source
let sourceKey = null;
let code = "";

// ------------------------------------------------------------------ source

function fromStatus(s) {
  if (src === "run") {
    const side = s.side;
    if (!side) return null;
    return {
      key: `${side.name}|${side.steps.length}|${side.url ?? ""}`,
      live: !!s.run && side.passed == null,
      pill: side.passed === true ? ["passed", "Passed"] : side.passed === false ? ["failed", "Failed"] : s.run ? ["running", progress(side)] : ["", "Stopped"],
      doc: { name: side.name, url: side.url ?? "", steps: side.steps.map(({ command, target, value, state, error }) => ({ command, target, value, state, error })) },
    };
  }
  const rec = s.rec ?? { on: false, steps: [] };
  const side = toSide(rec);
  return {
    key: `rec|${rec.url}`,
    live: rec.on,
    pill: rec.on ? ["recording", `● Recording · ${rec.steps.length}`] : ["", `${rec.steps.length} recorded`],
    // The recording's own first step is the page it started on.
    doc: { name: "Recorded", url: side.url, steps: side.tests[0].commands },
  };
}

function progress(side) {
  const done = side.steps.filter((c) => c.state === "ok" || c.state === "fail").length;
  return `Running · step ${Math.min(done + 1, side.steps.length)} of ${side.steps.length}`;
}

async function sync() {
  const s = await send({ type: "status" });
  if (!s?.ok) return;
  code = s.code ?? code;
  showCmd();
  const got = fromStatus(s);
  if (!got) {
    if (!doc.steps.length) note(src === "run" ? "No test has run in this browser yet. You can still write one here, or open a .side file." : "Nothing recorded yet.");
    return;
  }
  setPill(...got.pill);
  const wasLocked = locked;
  locked = got.live;
  // Live, the source wins; after, it does until the person edits.
  if (got.live || !dirty) {
    const next = JSON.stringify(got.doc);
    if (next !== JSON.stringify(doc) || wasLocked !== locked) { doc = got.doc; dirty = false; sourceKey = got.key; render(); }
  }
  if (wasLocked && !locked) {
    toast(src === "run" ? "The run ended: you can edit the steps now." : "Recording stopped: edit the steps; the agent gets your version.");
  }
  note(locked
    ? (src === "run" ? "Commonshell is running this test in the allowed tab. The steps update as it goes; editing unlocks when it ends." : "Recording. Do the steps in the test tab; they appear here. Stop recording in the popup to edit them.")
    : src === "recording" ? "The agent reads these steps with browser_get_recording, including your edits." : dirty ? "Your edited copy. Download it to keep it as a .side file." : "");
}

// ------------------------------------------------------------------ render

function showCmd() {
  $("cmd").textContent = `cs test --side ${fileName()} --target remote --browser ${code ? code.slice(0, 14) + "…" : "<code>"}`;
  const n = doc.steps.length, ok = doc.steps.filter((c) => c.state === "ok").length, bad = doc.steps.filter((c) => c.state === "fail").length;
  $("count").textContent = `${n} step${n === 1 ? "" : "s"}${ok ? ` · ${ok} passed` : ""}${bad ? ` · ${bad} failed` : ""}`;
}

function render() {
  showCmd();
  $("name").value = doc.name;
  $("url").value = doc.url;
  for (const el of [$("name"), $("url"), $("add"), $("import")]) el.disabled = locked;
  $("empty").hidden = doc.steps.length > 0;
  const focus = document.activeElement?.dataset;
  const at = focus?.i != null ? [Number(focus.i), focus.f] : null;
  $("steps").replaceChildren(...doc.steps.map(row));
  if (at) document.querySelector(`[data-i="${at[0]}"][data-f="${at[1]}"]`)?.focus();
  document.querySelector("#steps .running")?.scrollIntoView({ block: "nearest", behavior: "smooth" });
}

function row(step, i) {
  const r = document.createElement("div");
  r.className = `row ${step.state ?? ""} ${step.command.startsWith("//") ? "comment" : ""}`;
  r.setAttribute("role", "row");
  const icon = { ok: "✓", fail: "✗", running: "●", waiting: "○" }[step.state] ?? "";
  const num = document.createElement("span");
  num.className = "num";
  num.innerHTML = "<i></i><b></b>";
  num.firstChild.textContent = icon;
  num.lastChild.textContent = i + 1;
  r.append(num);
  for (const f of ["command", "target", "value"]) {
    const input = document.createElement("input");
    input.className = `cell ${f === "command" ? "cmd" : ""}`;
    input.value = step[f] ?? "";
    input.dataset.i = i;
    input.dataset.f = f;
    input.spellcheck = false;
    input.disabled = locked;
    input.setAttribute("aria-label", `Step ${i + 1} ${f}`);
    if (f === "command") input.setAttribute("list", "commands");
    if (f === "target") input.placeholder = "id=, css=, xpath=, linkText=…";
    input.addEventListener("input", () => {
      doc.steps[i][f] = input.value;
      if (doc.steps[i].state) { delete doc.steps[i].state; delete doc.steps[i].error; r.className = "row"; r.querySelector(".num i").textContent = ""; r.querySelector(".err")?.remove(); showCmd(); }
      changed();
    });
    input.addEventListener("keydown", (e) => keys(e, i, f));
    r.append(input);
  }
  const acts = document.createElement("span");
  acts.className = "acts";
  for (const [label, title, fn, cls] of [["↑", "Move up (Alt+↑)", () => move(i, -1)], ["↓", "Move down (Alt+↓)", () => move(i, 1)], ["+", "Add a step below", () => insert(i + 1)], ["✕", "Delete step", () => remove(i), "del"]]) {
    const b = document.createElement("button");
    b.textContent = label;
    b.title = title;
    b.setAttribute("aria-label", `${title} (step ${i + 1})`);
    b.disabled = locked || (label === "↑" && i === 0) || (label === "↓" && i === doc.steps.length - 1);
    if (cls) b.className = cls;
    b.addEventListener("click", fn);
    acts.append(b);
  }
  r.append(acts);
  if (step.state === "fail" && step.error) {
    const err = document.createElement("span");
    err.className = "err";
    err.textContent = step.error;
    r.append(err);
  }
  return r;
}

function keys(e, i, f) {
  if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) { e.preventDefault(); move(i, e.key === "ArrowUp" ? -1 : 1, f); }
  else if (e.key === "Enter" && f === "value" && i === doc.steps.length - 1) { e.preventDefault(); insert(i + 1); }
}

// ------------------------------------------------------------------ edits

function changed() {
  dirty = true;
  saveDraft();
  if (src === "recording") pushRecording();
}

function move(i, by, f = "command") {
  const j = i + by;
  if (locked || j < 0 || j >= doc.steps.length) return;
  [doc.steps[i], doc.steps[j]] = [doc.steps[j], doc.steps[i]];
  changed(); render();
  const el = document.querySelector(`[data-i="${j}"][data-f="${f}"]`);
  el?.focus();
  el?.closest(".row").classList.add("flash");
}

function insert(at) {
  if (locked) return;
  doc.steps.splice(at, 0, { command: "", target: "", value: "" });
  changed(); render();
  document.querySelector(`[data-i="${at}"][data-f="command"]`)?.focus();
}

let undo = null;
function remove(i) {
  if (locked) return;
  const [gone] = doc.steps.splice(i, 1);
  undo = () => { doc.steps.splice(i, 0, gone); changed(); render(); };
  changed(); render();
  toast(`Deleted step ${i + 1}.`, "Undo", () => { undo?.(); undo = null; });
}

let draftTimer;
function saveDraft() {
  clearTimeout(draftTimer);
  draftTimer = setTimeout(() => chrome.storage.local.set({ [DRAFT]: { sourceKey, doc } }), 300);
}

let pushTimer;
function pushRecording() {
  clearTimeout(pushTimer);
  pushTimer = setTimeout(async () => {
    const [first, ...rest] = doc.steps;
    // The first step opens the start page; the rest are what the agent reads.
    const url = first?.command === "open" ? new URL(first.target || "/", doc.url || "about:blank").href : doc.url;
    const steps = (first?.command === "open" ? rest : doc.steps).map(({ command, target, value }) => ({ command, target, value }));
    const res = await send({ type: "record-set", url, steps });
    if (!res?.ok) toast(`Couldn't update the recording: ${res?.error}`);
  }, 400);
}

$("name").addEventListener("input", () => { doc.name = $("name").value; showCmd(); changed(); });
$("url").addEventListener("input", () => { doc.url = $("url").value; changed(); });
$("add").addEventListener("click", () => insert(doc.steps.length));

// ------------------------------------------------------------- .side in/out

function side() {
  const name = doc.name.trim() || "Untitled";
  return {
    id: crypto.randomUUID(), version: "2.0", name, url: doc.url.trim(), urls: doc.url.trim() ? [doc.url.trim()] : [], plugins: [],
    tests: [{ id: crypto.randomUUID(), name, commands: doc.steps.map(({ command, target, value }) => ({ id: crypto.randomUUID(), comment: "", command: command.trim(), target, targets: [], value })) }],
    suites: [], snapshot: { tests: [], dependencies: {}, jest: { extraGlobals: [] } },
  };
}
const fileName = () => `${(doc.name.trim() || "test").replace(/[^\w.-]+/g, "-").replace(/^-|-$/g, "").toLowerCase() || "test"}.side`;

function download() {
  const blank = doc.steps.findIndex((c) => !c.command.trim());
  if (blank >= 0) { toast(`Step ${blank + 1} has no command.`); document.querySelector(`[data-i="${blank}"][data-f="command"]`)?.focus(); return; }
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([JSON.stringify(side(), null, 2)], { type: "application/json" }));
  a.download = fileName();
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  toast(`Saved ${a.download}`);
}

$("download").addEventListener("click", download);
$("copy").addEventListener("click", async () => { await navigator.clipboard.writeText(JSON.stringify(side(), null, 2)); toast("Copied the .side JSON."); });
$("copy-cmd").addEventListener("click", async () => {
  await navigator.clipboard.writeText(`cs test --side ${fileName()} --target remote --browser ${code || "<code>"}`);
  toast("Copied the command (with this browser's code).");
});
$("import").addEventListener("click", () => $("file").click());
$("file").addEventListener("change", async () => {
  const f = $("file").files[0];
  if (!f) return;
  try {
    const p = JSON.parse(await f.text());
    const t = p.tests?.[0];
    if (!t || !Array.isArray(t.commands)) throw new Error("no tests in it");
    doc = { name: t.name ?? p.name ?? "", url: p.url ?? "", steps: t.commands.map((c) => ({ command: String(c.command ?? ""), target: String(c.target ?? ""), value: String(c.value ?? "") })) };
    changed(); render();
    toast(`Opened ${f.name}${p.tests.length > 1 ? ` (its first test, "${t.name}")` : ""}.`);
  } catch (e) {
    toast(`That isn't a .side file: ${e.message}`);
  }
  $("file").value = "";
});
addEventListener("keydown", (e) => { if ((e.metaKey || e.ctrlKey) && e.key === "s") { e.preventDefault(); download(); } });

// ------------------------------------------------------------------ chrome

function setPill(cls, text) { $("pill").className = `pill ${cls}`; $("pill").textContent = text; }
function note(text) { $("note").hidden = !text; $("note").textContent = text; }

let toastTimer;
function toast(text, action, fn) {
  const t = $("status");
  t.textContent = text;
  if (action) {
    const b = document.createElement("button");
    b.textContent = action;
    b.style.cssText = "margin-left:10px;padding:1px 8px;color:var(--ink-fg);border-color:var(--ink-fg)";
    b.addEventListener("click", () => { fn(); t.textContent = ""; });
    t.append(b);
  }
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.textContent = ""; }, action ? 6000 : 2500);
}

// Start from the saved draft when it's of the same source.
const { [DRAFT]: draft } = await chrome.storage.local.get(DRAFT);
const first = fromStatus((await send({ type: "status" })) ?? {});
if (draft && (!first || (!first.live && draft.sourceKey === first.key))) { doc = draft.doc; sourceKey = draft.sourceKey; dirty = true; }
render();
await sync();
setInterval(sync, 1000);
