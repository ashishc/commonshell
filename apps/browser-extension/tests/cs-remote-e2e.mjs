// End-to-end tests for the Commonshell Browser Link: the real extension in a
// throwaway Chrome, reached with the connection code from its popup over the
// end-to-end encrypted link, by the real Rust runner (`cs test --target
// remote --browser <code>`) and by the MCP server agents use
// (extension/mcp). The link goes through the public iroh relays, as it
// does between two computers, so this needs the internet (outbound only;
// nothing listens on a network port here).
//
//   node cs-remote-e2e.mjs [case ...]      (no names: all cases)
//
// Env: CS_CHROMEDRIVER (path, required), CS_CHROME, CS_BIN (default
// target/debug/cs), CS_EXT_DIR (e.g. the unzipped store package), CS_HEADED=1 to watch.

import { spawn, spawnSync } from "node:child_process";
import net from "node:net";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { launchChrome, startChromedriver, WebDriver, sleep } from "./chrome.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const EXT_DIR = process.env.CS_EXT_DIR ?? path.resolve(HERE, ".."); // CS_EXT_DIR: e.g. the unzipped store package
const ROOT = path.resolve(HERE, "../../..");
const FIXTURES = path.join(HERE, "fixtures");
const CS = process.env.CS_BIN ?? path.join(ROOT, "target/debug/cs");
const MCP = path.join(ROOT, "apps/browser-mcp/server.mjs");
const CHROMEDRIVER = process.env.CS_CHROMEDRIVER;
if (!CHROMEDRIVER) { console.error("set CS_CHROMEDRIVER"); process.exit(2); }
for (const [what, p] of [["cs", CS]]) {
  if (!fs.existsSync(p)) { console.error(`no ${what} at ${p}`); process.exit(2); }
}
if (!fs.existsSync(path.join(EXT_DIR, "pkg/cs_web_bg.wasm"))) { console.error("no apps/browser-extension/pkg: run scripts/build-extension.sh"); process.exit(2); }

function assert(cond, msg) { if (!cond) throw new Error("assertion failed: " + msg); }
const log = (...a) => console.log("   ", ...a);

function serveFixtures() {
  return new Promise((resolve) => {
    const srv = http.createServer((req, res) => {
      const u = new URL(req.url, "http://x");
      // /slow?ms=N: a page that takes N ms to answer.
      // (the page starts at once and finishes loading after N ms).
      if (u.pathname === "/slow") { res.writeHead(200, { "content-type": "text/html" }); res.write("<title>Slow</title>slow" + " ".repeat(2048)); setTimeout(() => res.end("done"), Number(u.searchParams.get("ms")) || 3000); return; }
      const name = path.basename(u.pathname) || "form.html";
      const file = path.join(FIXTURES, name);
      if (!name.endsWith(".html") || !fs.existsSync(file)) { res.writeHead(404); res.end("not found"); return; }
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      res.end(fs.readFileSync(file));
    });
    srv.listen(0, "127.0.0.1", () => resolve({ url: `http://127.0.0.1:${srv.address().port}`, close: () => srv.close() }));
  });
}

function startCs(env, sideFile, { timeoutSecs = 60, code = env.code } = {}) {
  const side = path.resolve(FIXTURES, sideFile);
  const args = ["test", env.fixtures.url, "--side", side, "--target", "remote", "--browser", code, "--no-visual", "--no-reflect"];
  const proc = spawn(CS, args, {
    env: { ...process.env, COMMONSHELL_HOME: env.home, COMMONSHELL_REMOTE_TIMEOUT_SECS: String(timeoutSecs) },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let output = "";
  proc.stdout.on("data", (d) => { output += d; });
  proc.stderr.on("data", (d) => { output += d; });
  const done = new Promise((resolve) => proc.on("exit", (code) => resolve(code)));
  return {
    get output() { return output; },
    async exit(ms = 120_000) {
      const r = await Promise.race([done, sleep(ms).then(() => "timeout")]);
      if (r === "timeout") { proc.kill("SIGKILL"); throw new Error("cs test didn't finish\n" + output); }
      return r;
    },
  };
}

// The MCP server over stdio, as an agent's client runs it.
function startMcp(env) {
  const proc = spawn(process.execPath, [MCP, "--out", path.join(env.home, "captures")], {
    env: { ...process.env, COMMONSHELL_BROWSER_CODE: env.code, COMMONSHELL_BROWSER_DEBUG: "1" },
    stdio: ["pipe", "pipe", "pipe"],
  });
  let buf = "", n = 0, err = "";
  const waiting = new Map();
  proc.stdout.on("data", (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, i); buf = buf.slice(i + 1);
      try { const j = JSON.parse(line); waiting.get(j.id)?.(j); waiting.delete(j.id); } catch {}
    }
  });
  proc.stderr.on("data", (d) => { err += d; });
  const send = (method, params) => {
    const id = ++n;
    const reply = new Promise((r) => waiting.set(id, r));
    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    return reply;
  };
  return {
    send,
    async tool(name, args = {}) {
      const j = await send("tools/call", { name, arguments: args });
      const r = j.result;
      if (!r || r.isError) throw new Error(`${name}: ${JSON.stringify(j).slice(0, 400)}\n${err}`);
      return r;
    },
    text: (r) => r.content.find((c) => c.type === "text")?.text ?? "",
    kill: () => proc.kill(),
  };
}

// CS_SHOTS=<dir>: a screenshot of the open page, for looking at the UI.
async function shot(env, name) {
  if (process.env.CS_SHOTS) fs.writeFileSync(path.join(process.env.CS_SHOTS, `${name}.png`), Buffer.from(await env.d.cmd("GET", "/screenshot"), "base64"));
}

async function withPopup(env, fn) { await openPopup(env); try { return await fn(); } finally { await closePopup(env); } }

// Pick where the agent runs in the popup (custom with a URL: type it, click Use);
// then the new code and what the popup shows.
async function useMode(env, mode, url) {
  return withPopup(env, async () => {
    const before = await env.d.exec("return document.getElementById('code').value");
    await env.d.waitFor(() => env.d.exec("return !!document.querySelector('input[name=mode]:checked')"), 10_000, "the choices");
    // Over relay only opens the relay choices: nothing switches until one is picked.
    const opened = await env.d.exec(`document.getElementById('copied').textContent = '';
      const top = document.querySelector('input[name=mode][value=${mode === "local" ? "local" : "relay"}]');
      const was = document.querySelector('input[name=mode]:checked')?.value;
      if (!top.checked) top.click();
      return { was, picked: document.querySelector('input[name=relay]:checked')?.value ?? null }`);
    if (mode !== "local" && opened.was === "local") {
      await sleep(500);
      const t = await env.d.exec("return document.getElementById('copied').textContent");
      if (opened.picked || /Using/.test(t)) throw new Error(`Over relay picked a relay by itself (${opened.picked ?? t})`);
    }
    await env.d.exec(`${url !== undefined
        // My relay → its URL → Use (its hosting steps show there).
        ? `const r = document.querySelector('input[name=relay][value=custom]'); if (!r.checked) r.click();
           document.getElementById('relay-url').value = ${JSON.stringify(url)}; document.getElementById('relay-url').dispatchEvent(new Event('input')); document.getElementById('relay-save').click();`
        : mode === "local" ? ""
        // Public relay, or "relay": back to My relay (saved), one click.
        : `const r = document.querySelector('input[name=relay][value=${mode === "public" ? "public" : "custom"}]'); if (r.checked) document.getElementById('copied').textContent = 'Using it already'; else r.click();`} return 1`);
    const msg = await env.d.waitFor(() => env.d.exec("const t = document.getElementById('copied').textContent; return /Using|Could not/.test(t) && t"), 20_000, `switched to ${mode}`);
    if (/Could not/.test(msg)) return { msg };
    await sleep(300); await shot(env, `popup-${mode}`);
    const code = await env.d.waitFor(() => env.d.exec(`const c = document.getElementById('code').value; return c.startsWith('csb1.') && c !== ${JSON.stringify(before)} && c`), 20_000, "a new code").catch(() => before);
    // The public relay: the code names it once it answers.
    if (mode === "public") await env.d.waitFor(() => env.d.exec("return /public, n0/.test(document.getElementById('relay-now').textContent)"), 30_000, "the code names the public relay");
    return popupState(env, { msg });
  });
}

async function popupState(env, more = {}) {
  const st = await env.d.exec("return { now: document.getElementById('relay-now').textContent, chip: document.getElementById('chip-text').textContent, mode: document.querySelector('input[name=mode]:checked')?.value, url: document.getElementById('relay-url').value, saved: document.getElementById('relay-saved').textContent, code: document.getElementById('code').value }");
  Object.assign(st, more);
  try { st.addr = JSON.parse(Buffer.from(st.code.slice(5), "base64url")).addr; } catch {}
  return st;
}

// Remove my relay (`removed`: what the popup shows then); then, for the
// cases that follow, the public relay.
async function removeRelay(env) {
  const removed = await withPopup(env, async () => {
    const before = await env.d.exec("return document.getElementById('code').value");
    await env.d.waitFor(() => env.d.exec("return !document.getElementById('relay-remove').hidden || !document.getElementById('relay-url').value"), 10_000, "Remove shown");
    if (await env.d.exec("return document.getElementById('relay-remove').hidden")) return popupState(env);
    await env.d.exec("document.getElementById('relay-remove').click(); return 1");
    await env.d.waitFor(() => env.d.exec("return /Using|Could not/.test(document.getElementById('copied').textContent)"), 20_000, "removed");
    await env.d.waitFor(() => env.d.exec(`const c = document.getElementById('code').value; return c.startsWith('csb1.') && c !== ${JSON.stringify(before)} && /n0|127\\.0\\.0\\.1/.test(document.getElementById('relay-now').textContent)`), 30_000, "a new code").catch(() => {});
    return popupState(env);
  });
  return { ...(await useMode(env, "public")), removed };
}

const cases = {
  async pass(env) {
    const run = startCs(env, "external.side");
    const code = await run.exit();
    log(run.output.trim().split("\n").slice(-4).join("\n    "));
    assert(code === 0, `cs test passed (exit ${code})\n${run.output}`);
    await env.d.switchToUrl((x) => x.startsWith(env.fixtures.url), 10_000);
    const h = await env.d.exec("return document.getElementById('h').textContent");
    assert(h === "Saved bob l", "the page shows the run's work: " + h);
    // The popup shows the .side that ran, each step passed, and the count.
    await openPopup(env);
    const side = await env.d.waitFor(() => env.d.exec(`const s = document.getElementById('side'); return !s.hidden && {
      name: document.getElementById('side-name').textContent, result: document.getElementById('side-result').textContent,
      steps: document.querySelectorAll('#side-steps li').length, ok: document.querySelectorAll('#side-steps li.ok').length,
      first: document.querySelector('#side-steps li')?.textContent, usage: document.getElementById('usage').textContent }`), 5000, "the popup's test steps");
    const cmds = await env.d.exec("const t = document.getElementById('tab-commands'); const shown = !t.hidden; t.click(); return [shown, document.getElementById('side').getClientRects().length > 0, document.getElementById('pane-connect').hidden, t.textContent]");
    assert(cmds[0] && cmds[1] && cmds[2] && cmds[3].includes(String(side.steps)), "a test's steps are in the Commands tab: " + JSON.stringify(cmds));
    await shot(env, "popup-commands-test");
    await closePopup(env);
    assert(side.name.includes("External form") && /passed/.test(side.result), "names the test and its result: " + JSON.stringify(side));
    assert(side.steps >= 5 && side.ok === side.steps && side.first.startsWith("open"), "lists every step as passed: " + JSON.stringify(side));
    assert(/[1-9]\d* tests? run here/.test(side.usage), "counts the test: " + side.usage);
    log(`popup: ${side.steps} steps ${side.result.trim()}; ${side.usage.trim()}`);
    // The editor shows the same steps, marked, and edits them.
    await openPopup(env);
    await env.d.navigate(`chrome-extension://${env.chrome.extId}/editor.html?src=run`);
    const ed = await env.d.waitFor(() => env.d.exec(`return document.querySelectorAll('#steps .row').length > 0 && {
      rows: document.querySelectorAll('#steps .row').length, ok: document.querySelectorAll('#steps .row.ok').length,
      name: document.getElementById('name').value, url: document.getElementById('url').value, pill: document.getElementById('pill').textContent,
      locked: document.querySelector('#steps input').disabled }`), 5000, "the editor's steps");
    assert(ed.rows === side.steps && ed.ok === ed.rows && ed.name === "External form" && ed.url === env.fixtures.url && /Passed/.test(ed.pill) && !ed.locked, "the editor shows the run: " + JSON.stringify(ed));
    const edited = await env.d.exec(`
      const v = document.querySelector('[data-i="0"][data-f="target"]'); v.value = '/form.html?x=1'; v.dispatchEvent(new Event('input'));
      document.getElementById('add').click();
      const c = document.querySelector('[data-i="${side.steps}"][data-f="command"]'); c.value = 'assertTitle'; c.dispatchEvent(new Event('input'));
      document.querySelector('[data-i="1"]').closest('.row').querySelector('.del').click();
      const before = document.querySelectorAll('#steps .row').length;
      document.querySelector('#status button').click();
      return { before, after: document.querySelectorAll('#steps .row').length, first: document.querySelector('[data-i="0"][data-f="target"]').value,
        last: document.querySelector('[data-i="${side.steps}"][data-f="command"]').value, ok0: document.querySelector('#steps .row').classList.contains('ok') }`);
    assert(edited.before === side.steps && edited.after === side.steps + 1 && edited.first === "/form.html?x=1" && edited.last === "assertTitle" && !edited.ok0, "edits, adds, deletes and undoes: " + JSON.stringify(edited));
    if (process.env.CS_SHOTS) { await env.d.exec("scrollTo(0, 0); return 1"); fs.writeFileSync(path.join(process.env.CS_SHOTS, "editor.png"), Buffer.from(await env.d.cmd("GET", "/screenshot"), "base64")); }
    await closePopup(env);
  },

  async tab_closed(env) {
    const run = startCs(env, "external-slow.side");
    await env.d.switchToUrl((x) => x.startsWith(env.fixtures.url), 15_000);
    await sleep(1000);
    await env.d.closeWindow();
    await env.d.switchTo((await env.d.handles())[0]);
    const code = await run.exit(30_000);
    assert(code !== 0 && run.output.includes("Chrome ended the test run: tab closed"), "says the tab closed:\n" + run.output);
    log("tab closed ->", (run.output.match(/.*Chrome ended.*/) || [""])[0].trim().slice(0, 140));
  },

  // An agent through the MCP server: start (no Allow), then drive, screenshot and record the tab.
  // A YouTube watch page plays in the session's tab (the real site; only when named).
  async youtube(env) {
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
      await mcp.tool("browser_start", { name: "YouTube check" });
      await mcp.tool("browser_navigate", { url: process.env.CS_YT_URL ?? "https://www.youtube.com/watch?v=aqz-KE-bpKQ" });
      const ev = async (e) => JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: e })));
      const state = "(() => { const v = document.querySelector('video'); return v ? {t: v.currentTime, paused: v.paused, ready: v.readyState, err: v.error && v.error.message, vis: document.visibilityState, src: !!v.currentSrc} : null })()";
      let s = null;
      for (let i = 0; i < 30 && !s; i++) { await sleep(1000); s = await ev(state); }
      log("loaded:", JSON.stringify(s));
      await sleep(3000);
      const b = await ev(state);
      log("after 3 s:", JSON.stringify(b));
      assert(b && !b.paused && b.t > s.t, "the video plays: " + JSON.stringify([s, b]));
      await mcp.tool("browser_stop");
    } finally { mcp.kill(); }
  },

  // A script, not an agent: the commonshell-browser library, from JavaScript (and Python if present).
  async client(env) {
    const { connect } = await import(path.join(HERE, "../client/index.mjs"));
    // The MCP tool API from the popup's one-file download, as its prompt tells an agent.
    process.env.XDG_CACHE_HOME = path.join(env.home, "cache");
    const { mcp } = await import(pathToFileURL(env.bundle).href);
    const b = await mcp(env.code, { name: "JS MCP script" });
    try {
      const names = (await b.tools()).map((t) => t.name);
      assert(["browser_start", "browser_navigate", "browser_snapshot", "browser_click"].every((n) => names.includes(n)), "MCP: lists the tools: " + names);
      await b.call("browser_start", { name: "JS MCP check" });
      await b.call("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      let snap = "";
      for (let i = 0; i < 20 && !/id=agree/.test(snap); i++) { await sleep(250); snap = JSON.stringify(await b.call("browser_snapshot")); }
      assert(/id=agree/.test(snap), "MCP: a snapshot with locators: " + snap.slice(0, 300));
      await b.call("browser_click", { target: "id=agree" });
      assert((await b.call("browser_evaluate", { expression: "document.getElementById('agree').checked" })) === true, "MCP: clicked");
      assert((await b.call("browser_screenshot")).image?.length > 1000, "MCP: a screenshot");
      await b.call("browser_stop");
      log("mcp api ->", names.length, "tools");
    } finally { b.close(); }
    const browser = await connect(env.code, { name: "JS script" });
    try {
      const tab = await browser.start("JS check");
      await tab.navigate(`${env.fixtures.url}/form.html`);
      let title = "";
      for (let i = 0; i < 20 && title !== "CS external form"; i++) { await sleep(250); title = await tab.evaluate("document.title"); }
      assert(title === "CS external form", "JS: drives the tab: " + title);
      assert((await tab.screenshot()).length > 1000, "JS: a screenshot");
      await tab.stop();
    } finally { browser.close(); }
    const pySrc = path.join(ROOT, "apps/browser-lib/python/src");
    if (fs.existsSync(pySrc)) {
      const py = `import sys, time\nsys.path.insert(0, ${JSON.stringify(pySrc)})\nfrom commonshell_browser import BrowserLink\nwith BrowserLink(${JSON.stringify(env.code)}) as b:\n    b.start("Python check")\n    b.navigate(${JSON.stringify(`${env.fixtures.url}/form.html`)})\n    t = ""\n    for _ in range(20):\n        time.sleep(0.25)\n        t = b.evaluate("document.title")\n        if t == "CS external form": break\n    print(t, len(b.screenshot()) > 1000)\n    b.stop()\n`;
      // Not spawnSync: this process serves the fixture pages the tab loads.
      const r = await new Promise((resolve) => {
        // Python through the downloaded file too.
        const p = spawn("python3", ["-I", "-c", py], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, COMMONSHELL_BROWSER_CLIENT: env.bundle } });
        const o = { stdout: "", stderr: "" };
        p.stdout.on("data", (d) => { o.stdout += d; });
        p.stderr.on("data", (d) => { o.stderr += d; });
        const kill = setTimeout(() => p.kill(), 90_000);
        p.on("exit", (status) => { clearTimeout(kill); resolve({ ...o, status }); });
      });
      assert(r.status === 0 && r.stdout.trim() === "CS external form True", `Python: drives the tab: ${r.stdout}${r.stderr}`);
      log("python ->", r.stdout.trim());
    }
  },

  // Loading pages keeps the session: navigate, location.reload(), a cross-site
  // load, and a load that does detach Chrome's debugger (a chrome:// page, then
  // back): the extension attaches to the same tab again. Plus url_contains,
  // the active tab, the unwrapped evaluate and the real load timeout message.
  async page_loads(env) {
    const A = `${env.fixtures.url}/form.html`;
    const B = A.replace("127.0.0.1", "localhost");
    const mcp = startMcp(env);
    const ev = async (expression) => {
      const r = await mcp.tool("browser_evaluate", { expression });
      if (r.isError) throw new Error(mcp.text(r));
      return JSON.parse(mcp.text(r));
    };
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E loads agent", version: "1" } });
      await mcp.tool("browser_start", { name: "Page loads" });
      const nav = async (url) => { const r = await mcp.tool("browser_navigate", { url }); if (r.isError) throw new Error(mcp.text(r)); return JSON.parse(mcp.text(r)); };
      assert((await nav(A)).url === A, "navigate reports where it is");
      assert((await ev("1 + 1")) === 2 && (await ev("document.title")) === "CS external form", "evaluate gives the value itself");
      await ev("setTimeout(() => location.reload(), 0), 'reloading'");
      await sleep(800);
      assert((await ev("location.href")) === A, "the session survives location.reload()");
      assert((await nav(B)).url === B && (await ev("location.href")) === B, "and a cross-site load");
      await mcp.tool("browser_stop");
      // url_contains: the tab left open, whatever has focus.
      const tabs0 = (await env.d.handles()).length;
      await mcp.tool("browser_start", { name: "By URL", urlContains: "localhost:" });
      assert((await ev("location.href")) === B, "urlContains picks that tab");
      assert((await env.d.handles()).length === tabs0, "and opens no tab");
      await mcp.tool("browser_stop");
      await mcp.tool("browser_start", { name: "Active tab", tab: "active" });
      assert(typeof (await ev("location.href")) === "string", "tab: active finds a tab");
      await mcp.tool("browser_stop");
    } finally { mcp.kill(); }

    // A load that does detach the debugger, then back to a web page.
    const { connect } = await import(path.join(HERE, "../client/index.mjs"));
    const browser = await connect(env.code, { name: "E2E detach script" });
    try {
      const tab = await browser.start("Detach check", { urlContains: "localhost:" });
      await env.d.switchToUrl((u) => u === B, 10_000);
      await env.d.navigate("chrome://version");
      await sleep(1500);
      await env.d.navigate(`${A}?back`);
      const href = await tab.evaluate("location.href");
      const info = await tab.info();
      log("after chrome://version and back:", href, "reattached", info.reattached);
      assert(href === `${A}?back`, "the session carries on in the same tab: " + href);
      assert(info.reattached >= 1, "the debugger was attached again: " + JSON.stringify(info));
      // A page that doesn't load in time says where the tab is, not "unreachable".
      const slow = await tab.navigate(`${env.fixtures.url}/slow?ms=4000`, { timeout: 1 }).then(() => null, (e) => String(e.message));
      assert(slow && /still loading after 1 s: the tab is at/.test(slow), "a load timeout names where the tab is: " + slow);
      await tab.stop();
    } finally { browser.close(); }
  },

  // Remove in the popup: the client is cut off, and can't come back with the same code.
  async remove(env) {
    const name = "E2E removed agent";
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name, version: "1" } });
      await mcp.tool("browser_start", { name: "Remove check" });
      await openPopup(env);
      const row = `[...document.querySelectorAll('#agents .agent')].find((e) => e.querySelector('.who').textContent.startsWith(' ${name} '))`;
      await env.d.waitFor(() => env.d.exec(`return !!${row}`), 5000, "the agent in the popup");
      await shot(env, "popup-agents");
      await env.d.exec(`${row}.querySelector('.remove').click(); return 1`);
      await env.d.waitFor(() => env.d.exec(`return !${row}`), 5000, "the agent gone from the popup");
      await closePopup(env);
      let back = null;
      for (let i = 0; i < 3 && !back; i++) {
        const r = await mcp.send("tools/call", { name: "browser_navigate", arguments: { url: `${env.fixtures.url}/form.html` } });
        if (r.result?.isError) back = mcp.text(r.result);
        else await sleep(500);
      }
      assert(back, "a removed agent can't use the tab again");
      log("refused:", back.slice(0, 120));
      await openPopup(env);
      await sleep(1500);
      assert(!(await env.d.exec(`return !!${row}`)), "and isn't listed again");
      await closePopup(env);
    } finally { mcp.kill(); }
  },

  async mcp(env) {
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
      const tools = (await mcp.send("tools/list", {})).result.tools.map((t) => t.name);
      assert(tools.includes("browser_snapshot") && tools.includes("browser_record_stop"), "lists tools: " + tools);
      const starting = mcp.tool("browser_start", { name: "Capture check" });
      await starting;
      await openPopup(env);
      await env.d.waitFor(() => env.d.exec(`return /^Connected · \\d+ clients?$/.test(document.querySelector('#agents h2')?.textContent) && [...document.querySelectorAll('#agents .agent')].some((e) => e.querySelector('.where').textContent === 'This computer' && e.querySelector('.who').textContent === ${JSON.stringify(` E2E agent on ${os.hostname()}`)} && e.querySelector('.ip').textContent === '127.0.0.1' && !!e.querySelector('.remove'))`), 5000, "the popup counts and names the agent, on this computer, with its IP")
        .catch(async (e) => { throw new Error(e.message + ": " + await env.d.exec("return document.getElementById('agents').textContent")); });
      const icon = async () => JSON.parse(await env.d.execAsync("const done = arguments[arguments.length - 1]; Promise.all([chrome.action.getBadgeText({}), chrome.action.getTitle({})]).then((r) => done(JSON.stringify(r)))"));
      const used = await icon();
      assert(used[0] === "USE" && used[1] === "In use by E2E agent", "the icon says it's in use: " + used);
      // Chrome has no getIcon: run icon.js in the popup and see that Chrome takes its frames.
      const pulse = JSON.parse(await env.d.execAsync(`const done = arguments[arguments.length - 1]; (async () => {
        const set = chrome.action.setIcon.bind(chrome.action), seen = new Set(); let failed = null, sheet = [];
        chrome.action.setIcon = (d) => { if (d.imageData) { const k = d.imageData[32].data.join(); if (!seen.has(k)) { seen.add(k); sheet.push(d.imageData[32]); } } return set(d).catch((e) => { failed = String(e); }); };
        const { inUse } = await import(chrome.runtime.getURL("icon.js"));
        await inUse("E2E agent"); await new Promise((r) => setTimeout(r, 1700)); await inUse(null); chrome.action.setIcon = set;
        const c = document.createElement("canvas"); c.width = 32 * sheet.length; c.height = 32; sheet.forEach((f, i) => c.getContext("2d").putImageData(f, 32 * i, 0));
        return { frames: seen.size, failed, png: c.toDataURL().split(",")[1] };
      })().then((r) => done(JSON.stringify(r)), (e) => done(JSON.stringify({ failed: String(e) })))`));
      assert(pulse.frames >= 4 && !pulse.failed, "the icon pulses: " + JSON.stringify({ ...pulse, png: 0 }));
      if (process.env.CS_ICON_SHEET) fs.writeFileSync(process.env.CS_ICON_SHEET, Buffer.from(pulse.png, "base64"));
      await closePopup(env);
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      await mcp.tool("browser_press_key", { key: "Shift" });
      const shown = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "document.getElementById('__cs_run')?.shadowRoot.textContent ?? ''" })));
      assert(shown.includes("E2E agent: press Shift"), "the page shows what the agent does: " + shown);
      // A label for as long as the agent has the tab, also on a page it loaded
      // without doing anything since; nothing on the page blinks (the icon does).
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html?again` });
      await sleep(8000);
      const mark = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "(() => { const r = document.getElementById('__cs_run')?.shadowRoot; return { text: r?.textContent, parts: r?.childElementCount, moving: r?.getAnimations().length }; })()" })));
      assert(mark.text && mark.parts === 1 && mark.moving === 0, "a still label: " + JSON.stringify(mark));
      await env.d.switchToUrl((x) => x.includes("/form.html?again"), 10_000);
      await shot(env, "agent-label");
      const snap = mcp.text(await mcp.tool("browser_snapshot"));
      const ref = (re) => { const m = new RegExp("\\[(\\d+)\\] " + re).exec(snap); assert(m, `snapshot has ${re}:\n${snap}`); return Number(m[1]); };
      // Locators from the DOM, ready for a .side step, and checked before use.
      assert(/button "Save".*target: id=save/.test(snap) && /a "Show more".*target: id=more-link/.test(snap), "the snapshot gives .side locators:\n" + snap);
      const loc = async (t) => JSON.parse(mcp.text(await mcp.tool("browser_locate", { target: t })));
      for (const t of ["id=save", "name=user", "xpath=//button[normalize-space()='Save']", "linkText=Show more", "css=#f button", "save"]) {
        const r = await loc(t);
        assert(r.matches === 1 && /good/.test(r.verdict), `${t} matches one: ` + JSON.stringify(r));
      }
      const many = await loc("css=input");
      assert(many.matches > 1 && /steadier/.test(many.verdict) && many.elements[0].steadier === "id=user", "css=input is ambiguous, with steadier ones: " + JSON.stringify(many));
      assert((await loc("id=nope")).matches === 0, "id=nope matches nothing");
      log("locate:", JSON.stringify(many).slice(0, 200));
      await mcp.tool("browser_record_start", { fps: 5 });
      await mcp.tool("browser_type", { ref: ref('input "Name"'), text: "ana" });
      await mcp.tool("browser_click", { target: "id=agree" });
      await mcp.tool("browser_click", { ref: ref('button "Save"') });
      const h = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "document.getElementById('h').textContent" })));
      assert(h === "Saved ana s", "typed, clicked and saved: " + h);
      await mcp.tool("browser_type", { selector: "#enter", text: "go", submit: true });
      const entered = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "document.getElementById('entered').textContent" })));
      assert(entered === "Entered go", "submit presses Enter: " + entered);
      const png = await mcp.tool("browser_screenshot");
      const img = png.content.find((c) => c.type === "image");
      assert(img?.mimeType === "image/png" && img.data.length > 1000, "returns a PNG");
      const shotPath = mcp.text(png).replace(/^Saved /, "");
      assert(fs.readFileSync(shotPath).subarray(1, 4).toString() === "PNG", "saves the PNG: " + shotPath);
      await sleep(1500);
      const rec = JSON.parse(mcp.text(await mcp.tool("browser_record_stop")));
      assert(rec.frames >= 3 && fs.statSync(rec.video).size > 1000, "saves a video: " + JSON.stringify(rec));
      log(`video ${rec.frames} frames in ${rec.seconds} s -> ${path.basename(rec.video)}`);
      assert(JSON.parse(mcp.text(await mcp.tool("browser_stop"))).stopped, "stops");
      assert(await env.d.exec("return !document.getElementById('__cs_run')"), "the label goes when the session ends");
      await withPopup(env, async () => {
        const free = await icon();
        assert(free[0] === "" && free[1] === "Commonshell Browser Link", "the icon goes back: " + free);
      });
    } finally {
      mcp.kill();
    }
  },

  // The on/off switch at the top right, and the .side commands the agent tried.
  // Pages that trip up browser agents: what a tool says must be what happened.
  async hard(env) {
    const pages = {
      "/iframe": '<h1>Outer</h1><iframe src="/inner" width=400 height=200></iframe>',
      "/inner": '<title>Inner</title><button id=pay onclick="this.textContent=\'Paid\'">Pay</button>',
      "/shadow": '<x-a></x-a><script>customElements.define("x-a",class extends HTMLElement{connectedCallback(){this.attachShadow({mode:"open"}).innerHTML="<button onclick=\\"this.textContent=\'Did it\'\\">Shadow buy</button>"}})</script>',
      "/covered": '<button id=b onclick="window.hit=1">Go</button><div style="position:fixed;inset:0">Cookie wall</div>',
      "/disabled": '<button id=b disabled>Go</button>',
      "/late": '<div id=r></div><script>setTimeout(()=>{r.innerHTML="<button id=late onclick=\\"window.hit=1\\">Late</button>"},1500)</script>',
      "/fields": '<input id=d type=date><input id=ro readonly><input id=pw type=password><label><input id=c type=checkbox style="display:none"><span>Agree</span></label>',
      "/opens": '<a id=a href="/closes" target=_blank>Open</a>',
      "/closes": '<title>Popup</title><button id=x onclick="window.close()">Done</button>',
      "/ask": '<button id=b onclick="window.ans=confirm(\'Sure?\')">Ask</button>',
      "/broken": '<script>console.error("boom-log");fetch("/fail");setTimeout(()=>{throw new Error("boom-throw")})</script>',
      "/big": Array.from({ length: 400 }, (_, i) => `<p>Row ${i}</p><button id=b${i}x>Do ${i}</button>`).join(""),
    };
    const srv = (await import("node:http")).createServer((q, r) => { const b = pages[q.url]; r.writeHead(b ? 200 : 500, { "content-type": "text/html" }); r.end(b ?? ""); }).listen(0, "127.0.0.1");
    await new Promise((r) => srv.once("listening", r));
    const mcp = startMcp(env);
    const T = async (n, a) => mcp.text(await mcp.tool(n, a));
    const no = (n, a) => mcp.tool(n, a).then((r) => { throw new Error(`${n} should have failed: ${mcp.text(r)}`); }, (e) => String(e.message));
    const ev = async (expression) => JSON.parse(await T("browser_evaluate", { expression }));
    const go = (p) => T("browser_navigate", { url: `http://127.0.0.1:${srv.address().port}${p}` });
    const ref = (snap, label) => Number(new RegExp(`\\[(\\d+)\\] \\w+ "${label}"`).exec(snap)?.[1]);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "Hard pages", version: "1" } });
      for (const [page, label, after] of [["/iframe", "Pay", "Paid"], ["/shadow", "Shadow buy", "Did it"]]) {
        await go(page);
        await T("browser_click", { ref: ref(await T("browser_snapshot"), label) });
        const snap = await T("browser_snapshot");
        assert(snap.includes(after), `${page}: seen and clicked:\n${snap}`);
        assert(!snap.includes("Hard pages"), "our own label isn't part of the page:\n" + snap);
      }
      await go("/covered");
      assert(/covered by <div>.*Cookie wall/.test(await no("browser_click", { target: "id=b" })) && (await ev("window.hit ?? 0")) === 0, "a covered click fails");
      await T("browser_click", { target: "id=b", force: true });
      await go("/disabled");
      assert(/disabled/.test(await no("browser_click", { target: "id=b" })), "a disabled click fails");
      await go("/late");
      await T("browser_click", { target: "id=late" });
      assert((await ev("window.hit")) === 1, "waits for a late button");
      await go("/fields");
      assert(/YYYY-MM-DD/.test(await no("browser_type", { target: "id=d", text: "31/12/2026" })), "a wrong date fails, with the format");
      assert(/2026-12-31/.test(await T("browser_type", { target: "id=d", text: "2026-12-31" })), "a date");
      assert(/read-only/.test(await no("browser_type", { target: "id=ro", text: "x" })), "a read-only field fails");
      const pw = await T("browser_type", { target: "id=pw", text: "s3cret-word" });
      assert(!pw.includes("s3cret") && !(await T("browser_snapshot")).includes("s3cret"), "a password isn't repeated: " + pw);
      await T("browser_click", { target: "id=c" });
      assert((await ev("document.getElementById('c').checked")) === true, "a styled checkbox, by its label");
      await go("/opens");
      const opened = await T("browser_click", { target: "id=a" });
      const id = Number(/use: (\d+)/.exec(opened)?.[1]);
      assert(id, "says it opened a tab: " + opened);
      await T("browser_tabs", { use: id });
      await T("browser_wait", { url: "/closes" });
      assert(await ev("!!document.getElementById('__cs_run')"), "the label follows");
      await T("browser_click", { target: "id=x" }).catch(() => {});
      await sleep(800);
      assert((await ev("location.pathname")) === "/opens", "back when it closes");
      assert(/isn't one of this session/.test(await no("browser_tabs", { use: 1 })), "only this session's tabs");
      await go("/ask");
      assert(/confirm box is open: "Sure\?"/.test(await T("browser_click", { target: "id=b" })), "says a dialog opened");
      assert(/handle_dialog/.test(await no("browser_snapshot")), "and so do other tools, at once");
      await T("browser_handle_dialog", { accept: false });
      assert((await ev("window.ans")) === false, "dismissed");
      await go("/broken");
      await sleep(400);
      const logs = await T("browser_console"), net = await T("browser_network", { failed: true });
      assert(/boom-log/.test(logs) && /boom-throw/.test(logs), "console: " + logs);
      assert(/GET .*\/fail 500/.test(net) && !/favicon/.test(net), "network: " + net);
      await go("/big");
      const big = await T("browser_snapshot");
      assert(/Elements 1 to 300 of 400/.test(big), "says it was cut");
      assert(/Do 399/.test(await T("browser_snapshot", { from: 301 })) && /Do 399/.test(await T("browser_snapshot", { find: "do 399" })), "and gives the rest");
      // An agent that is killed mid-session doesn't block the next one.
      mcp.kill();
      await sleep(1500);
      const next = startMcp(env);
      try { await next.tool("browser_start", { name: "Next agent" }); await next.tool("browser_stop"); } finally { next.kill(); }
    } finally { mcp.kill(); srv.close(); srv.closeAllConnections(); }
  },

  // Every recipe browser_help gives, done as it says.
  async guide(env) {
    const mcp = startMcp(env);
    const ev = async (expression) => JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression })));
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "Guide check", version: "1" } });
      assert(/^You are using a real Chrome/.test(mcp.text(await mcp.tool("browser_help"))), "browser_help works before a session");
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      await ev(`(() => { document.body.innerHTML = '<select id="s"><option value="a">A<option value="b">B</select><button id="hov">Hover</button><input id="up" type="file"><div style="height:3000px"></div>';
        window.got = {}; document.getElementById('s').addEventListener('change', (e) => { got.select = e.target.value; }); document.getElementById('hov').addEventListener('mouseover', () => { got.hover = true; }); document.getElementById('up').addEventListener('change', (e) => { got.file = e.target.files[0]?.name; }); return 1; })()`);
      const T = async (n, a) => mcp.text(await mcp.tool(n, a));
      await T("browser_select", { target: "id=s", option: "B" });
      await T("browser_hover", { target: "id=hov" });
      const file = path.join(env.home, "upload.txt");
      fs.writeFileSync(file, "hi");
      await T("browser_upload", { target: "css=input[type=file]", files: [file] });
      const got = await ev("got");
      assert(got.select === "b" && got.hover && got.file === "upload.txt", "dropdown, hover, upload: " + JSON.stringify(got));
      assert((await ev("document.getElementById('up').files[0].text()")) === "hi", "with its content");
      await ev("scrollBy(0, 600)");
      assert((await ev("scrollY")) > 300, "scrolls");
      const wide = await ev("innerWidth");
      await T("browser_resize", { width: 390, height: 844, mobile: true });
      assert((await ev("screen.width")) === 390, "phone size");
      await T("browser_resize", { reset: true });
      await sleep(300);
      assert((await ev("innerWidth")) === wide, "and back");
      await ev("(setTimeout(() => { document.body.insertAdjacentHTML('beforeend', '<p id=late>All done</p>'); }, 800), 1)");
      await T("browser_wait", { text: "All done" });
      await ev("(setTimeout(() => document.getElementById('late').remove(), 500), 1)");
      await T("browser_wait", { gone: "All done" });
      await mcp.tool("browser_stop");
      // An open tab, by its URL.
      const r = JSON.parse(mcp.text(await mcp.tool("browser_start", { urlContains: "/form.html" })));
      assert(r.url.includes("/form.html"), "uses the open tab: " + JSON.stringify(r));
      await mcp.tool("browser_stop");
    } finally { mcp.kill(); }
  },

  // The popup's prompt: per task, with what the person typed, kept when it closes.
  async prompt(env) {
    const read = () => env.d.exec("return { task: document.getElementById('task').value, what: document.getElementById('what').value, prompt: document.getElementById('prompt').textContent, mcp: document.getElementById('client-mcp').textContent }");
    await withPopup(env, async () => {
      await env.d.waitFor(async () => (await read()).prompt.includes("csb1."), 5000, "the prompt");
      await env.d.exec("const t = document.getElementById('task'), w = document.getElementById('what'); t.value = 'bug'; t.dispatchEvent(new Event('input')); w.value = 'the total is $& wrong'; w.dispatchEvent(new Event('input')); return 1");
      const p = await read();
      assert(p.prompt.startsWith("Reproduce this bug in my browser: the total is $& wrong") && p.prompt.includes("browser_help"), "the bug prompt: " + p.prompt);
      assert(!p.prompt.includes(env.code) && p.mcp.includes(env.code) && p.mcp.endsWith("--mcp"), "the code is short on screen, whole in the MCP command");
      await sleep(300);
    });
    await withPopup(env, async () => {
      await env.d.waitFor(async () => (await read()).what === "the total is $& wrong", 5000, "the draft is still there");
      assert((await read()).task === "bug", "and the task");
    });
  },

  // After Stop in the popup, the agent's next call must not open a new session.
  async stop_stays(env) {
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "Stopped agent", version: "1" } });
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      await openPopup(env);
      await env.d.waitFor(() => env.d.exec("return !document.getElementById('active').hidden"), 5000, "the popup shows the run");
      // Show the tab: from the popup to the agent's page (the popup then closes).
      const ask = (js) => env.d.execAsync(`const done = arguments[arguments.length - 1]; (async () => { ${js} })().then(done, (e) => done(String(e)))`);
      const shown = () => ask("return (await chrome.tabs.query({})).find((t) => t.url.includes('/form.html'))?.active");
      await ask("await chrome.tabs.update((await chrome.tabs.getCurrent()).id, { active: true }); return 1");
      assert((await shown()) === false, "the popup's tab is in front");
      assert((await ask("return chrome.runtime.sendMessage({ type: 'show-tab' })")).ok, "show-tab answers");
      assert((await shown()) === true, "Show the tab brings the agent's tab to the front");
      await env.d.exec("document.getElementById('stop').click(); return 1");
      await env.d.waitFor(() => env.d.exec("return document.getElementById('active').hidden"), 5000, "the run stopped");
      const said = [];
      for (let i = 0; i < 2; i++) said.push(await mcp.tool("browser_snapshot").then((r) => mcp.text(r), (e) => String(e?.message ?? e)));
      assert(said.every((t) => /pressed Stop.*ask the person/s.test(t)), "both calls say to ask first: " + said);
      assert(await env.d.exec("return document.getElementById('active').hidden"), "no new session");
      await closePopup(env);
      await mcp.tool("browser_start", { name: "Allowed again" });
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html?closing` });
      // Closing the tab ends it the same way.
      await env.d.switchToUrl((x) => x.includes("?closing"), 10_000);
      await closePopup(env);
      await sleep(500);
      const closed = await mcp.tool("browser_snapshot").then((r) => mcp.text(r), (e) => String(e?.message ?? e));
      assert(/tab was closed.*ask the person/s.test(closed), "says to ask after the tab was closed: " + closed);
      await mcp.tool("browser_start", { name: "Allowed again" });
      await mcp.tool("browser_stop");
    } finally { mcp.kill(); }
  },

  async switch_tried(env) {
    await openPopup(env);
    await env.d.exec("document.getElementById('tried-clear').click(); return 1");
    await env.d.exec("const e = document.getElementById('enabled'); if (e.checked) e.click(); return 1");
    await env.d.waitFor(() => env.d.exec("return document.getElementById('chip-text').textContent === 'Off' && !document.getElementById('enabled').checked"), 5000, "the popup says Off");
    await sleep(400); // the switch's slide
    assert(await env.d.exec("return getComputedStyle(document.querySelector('#enabled + span')).backgroundColor") !== await env.d.exec("return getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() && getComputedStyle(document.querySelector('.tabs [aria-selected=true]')).borderBottomColor"), "the switch isn't gold when off");
    await shot(env, "popup-off");
    // Headless chrome's popup tab has no focus or mouse: check the rule, then show the tip for the picture.
    const tip = await env.d.exec("const t = document.getElementById('headless-tip'); const hidden = getComputedStyle(t).display; const rule = [...document.styleSheets].flatMap((x) => [...x.cssRules]).some((r) => /\\.info:hover \\.tip/.test(r.selectorText ?? '')); t.style.display = 'block'; return [hidden, rule, t.textContent, !!document.querySelector('#pane-connect > p.muted:not([id])')?.textContent.includes('Ticked')]");
    assert(tip[0] === "none" && tip[1] && /background tab/.test(tip[2]) && !tip[3], "the Headless run text is in a hover tooltip, not under the box: " + JSON.stringify(tip));
    await shot(env, "popup-headless-tip");
    await env.d.exec("document.getElementById('headless-tip').style.display = ''; return 1");
    await closePopup(env);
    let mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E off", version: "1" } });
      const off = await Promise.race([mcp.send("tools/call", { name: "browser_start", arguments: { name: "Off check" } }).then((r) => r.result?.isError ? "error" : "worked"), sleep(8000).then(() => "timeout")]);
      assert(off !== "worked", "an agent can't connect while off");
      log("while off:", off);
    } finally { mcp.kill(); }
    await openPopup(env);
    await env.d.exec("document.getElementById('enabled').click(); return 1");
    await env.d.waitFor(() => env.d.exec("return document.getElementById('enabled').checked && document.getElementById('chip-text').textContent !== 'Off'"), 5000, "the popup is on again");
    await closePopup(env);
    mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E tried", version: "1" } });
      await mcp.tool("browser_start", { name: "Tried check" });
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      await mcp.tool("browser_type", { target: "id=user", text: "ana" });
      await mcp.tool("browser_click", { target: "id=agree" });
      const bad = await mcp.send("tools/call", { name: "browser_click", arguments: { target: "id=nope" } });
      assert(bad.result?.isError, "clicking nothing fails");
      await mcp.tool("browser_stop");
    } finally { mcp.kill(); }
    await openPopup(env);
    const rows = "[...document.querySelectorAll('#tried-steps li')].map((li) => li.className + ' ' + li.textContent)";
    await env.d.waitFor(() => env.d.exec(`return ${rows}.length >= 4`), 5000, "the tried commands in the popup");
    const got = await env.d.exec(`return ${rows}`);
    log("tried:", got.join(" | "));
    assert(/^ok open\s+http.*form\.html/.test(got[0]) && /^ok type\s+id=user\s+ana/.test(got[1]) && /^ok click\s+id=agree/.test(got[2]) && /^fail click\s+id=nope/.test(got[3]), "lists open, type, click and the failed click: " + got.join(" | "));
    assert(await env.d.exec("const t = document.getElementById('tab-commands'); if (t.hidden) return false; t.click(); return document.getElementById('tried-steps').getClientRects().length > 0"), "they are in the Commands tab");
    await shot(env, "popup-tried");
    const test = await env.d.exec("return !document.getElementById('side').hidden"); // an earlier case's test
    await env.d.exec("document.getElementById('tried-clear').click(); return 1");
    await env.d.waitFor(() => env.d.exec("return document.getElementById('tried').hidden"), 5000, "Clear empties it");
    if (!test) assert(await env.d.exec("return document.getElementById('tab-commands').hidden && !document.getElementById('pane-connect').hidden"), "with no commands left the tab goes, back to Connect");
    await closePopup(env);
  },

  // "Do not show the working tab (Headless run)": a background tab, no banner.
  async background(env) {
    const setShow = async (on) => {
      await openPopup(env);
      try {
        await env.d.exec(`const c = document.getElementById('headless'); if (c.checked === ${on}) c.click(); return true`);
        await env.d.waitFor(() => env.d.exec(`return /Saved/.test(document.getElementById('copied').textContent) || document.getElementById('headless').checked !== ${on}`), 3000, "saved");
        await sleep(300);
      } finally { await closePopup(env); }
    };
    await setShow(false);
    try {
      const run = startCs(env, "external.side");
      const targets = async () => (await (await fetch(`http://${env.chrome.debuggerAddress}/json`)).json()).filter((t) => t.type === "page" && t.url.includes("/form.html"));
      await env.d.waitFor(async () => (await targets()).length > 0, 15_000, "the test tab");
      const code = await run.exit();
      assert(code === 0, `passes in a background tab (exit ${code})\n${run.output}`);
      await env.d.switchToUrl((x) => x.includes("/form.html"), 10_000);
      const st = await env.d.exec("return {banner: !!document.getElementById('__cs_run'), h: document.getElementById('h').textContent}");
      assert(!st.banner && st.h === "Saved bob l", "no banner, and the work was done: " + JSON.stringify(st));
    } finally {
      await setShow(true);
    }
  },

  // The person records steps in the session's tab; the agent reads them, and
  // they run again as a .side test.
  async record(env) {
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
      const starting = mcp.tool("browser_start", { name: "Record check" });
      await starting;
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      assert(/Nothing recorded/.test(mcp.text(await mcp.tool("browser_get_recording"))), "nothing before Record");
      const popup = async (js) => { await openPopup(env); try { return await env.d.exec(js); } finally { await closePopup(env); } };
      await popup("document.getElementById('record').click(); return true");
      await sleep(500);
      // The person, with real input events (chromedriver) in the test tab.
      await env.d.switchToUrl((x) => x.includes("/form.html"), 10_000);
      await env.d.click(await env.d.find("#user"));
      await env.d.type(await env.d.find("#user"), "rec");
      await env.d.click(await env.d.find("#agree"));
      await env.d.click(await env.d.find("#save"));
      await env.d.waitFor(() => env.d.exec("return document.getElementById('h').textContent === 'Saved rec s'"), 5000, "the page saved");
      const shown = await env.d.waitFor(async () => {
        await openPopup(env);
        try {
          return await env.d.exec(`return document.querySelectorAll('#rec-steps li').length >= 3 && [...document.querySelectorAll('#rec-steps li')].map((l) => l.textContent)`);
        } finally { await closePopup(env); }
      }, 8000, "the popup's recorded steps");
      await popup("document.getElementById('record').click(); return true");
      log("recorded:", shown.join(" | "));
      const got = JSON.parse(mcp.text(await mcp.tool("browser_get_recording")));
      const cmds = got.steps.map((c) => `${c.command} ${c.target} ${c.value}`.trim());
      assert(!got.recording, "stopped recording");
      assert(cmds.includes("type id=user rec") && cmds.includes("click id=agree") && cmds.includes("click id=save"), "records type and clicks with locators: " + cmds.join(" | "));
      assert(got.side.tests[0].commands[0].command === "open" && got.side.tests[0].commands[0].target === "/form.html", "the .side opens the page: " + JSON.stringify(got.side.tests[0].commands[0]));
      await mcp.tool("browser_stop");
      // What was recorded runs as a test, with a check added.
      got.side.tests[0].commands.push({ command: "assertText", target: "id=h", value: "Saved rec s" });
      const file = path.join(env.home, "recorded.side");
      fs.writeFileSync(file, JSON.stringify(got.side));
      const run = startCs(env, file);
      const code = await run.exit();
      assert(code === 0, `the recorded .side passes (exit ${code})\n${run.output}`);
    } finally {
      mcp.kill();
    }
  },

  // "On this computer": the code names the relay on 127.0.0.1; cs test starts
  // it itself, and `cs relay` keeps it up for an MCP agent.
  async local(env) {
    const busy = await localRelayUp();
    if (busy) { log("skip: something already listens on 127.0.0.1:3340"); return; }
    try {
      const mine = await useMode(env, "local");
      assert(/^Using this computer only/.test(mine.msg), "switches: " + mine.msg);
      assert(mine.code !== env.code && JSON.stringify(mine.addr).includes("127.0.0.1:3340"), "the code names the local relay: " + JSON.stringify(mine.addr));
      assert(/Waiting for Commonshell/.test(mine.chip), "waits for a relay: " + mine.chip);
      const run = startCs(env, "external.side", { code: mine.code });
      const code = await run.exit();
      assert(code === 0, `cs test passes on this computer (exit ${code})\n${run.output}`);
      const relay = spawn(CS, ["relay"], { stdio: ["ignore", "pipe", "pipe"] });
      let relayLog = ""; relay.stdout.on("data", (d) => { relayLog += d; }); relay.stderr.on("data", (d) => { relayLog += d; });
      try {
        await sleep(500);
        const chip = await withPopup(env, () => env.d.waitFor(() => env.d.exec("const t = document.getElementById('chip-text').textContent; return /Ready|connected/.test(t) && t"), 30_000, "ready with cs relay"));
        log("with cs relay:", chip);
        const mcp = startMcp({ ...env, code: mine.code });
        try {
          await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
          const starting = mcp.tool("browser_start", { name: "Local" });
          await starting;
          const nav = JSON.parse(mcp.text(await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` })));
          assert(nav.title === "CS external form", "the agent works on this computer: " + JSON.stringify(nav));
          await mcp.tool("browser_stop");
        } finally { mcp.kill(); }
      } catch (e) { throw new Error(e.message + "\n" + relayLog); } finally { relay.kill(); }
    } finally {
      const pub = await useMode(env, "public").catch(() => ({}));
      if (pub.code) env.code = pub.code;
    }
  },

  // A relay you host: the code names it, and cs and agents go through it.
  async own_relay(env) {
    const bin = process.env.CS_IROH_RELAY ?? path.join(os.homedir(), ".cargo/bin/iroh-relay");
    if (!fs.existsSync(bin)) { log("skip: no iroh-relay (cargo install iroh-relay --features server)"); return; }
    const port = 3341 + Math.floor(Math.random() * 500);
    const cfg = path.join(env.home, "relay.toml");
    fs.writeFileSync(cfg, `enable_relay = true\nhttp_bind_addr = "127.0.0.1:${port}"\n`); // loopback only
    const relay = spawn(bin, ["--dev", "--config-path", cfg], { stdio: ["ignore", "pipe", "pipe"] });
    let relayLog = ""; relay.stdout.on("data", (d) => { relayLog += d; }); relay.stderr.on("data", (d) => { relayLog += d; });
    const url = `http://127.0.0.1:${port}`;
    try {
      await sleep(800);
      const mine = await useMode(env, "custom", url);
      assert(/^Using your relay/.test(mine.msg), "uses the relay: " + mine.msg + "\n" + relayLog);
      assert(mine.code !== env.code && mine.now.startsWith(url), "a new code on that relay: " + mine.now);
      assert(JSON.stringify(mine.addr).includes(`127.0.0.1:${port}`), "the code names the relay: " + JSON.stringify(mine.addr));
      log("own relay ->", mine.now);
      const run = startCs(env, "external.side", { code: mine.code });
      const code = await run.exit();
      assert(code === 0, `cs test passes through the own relay (exit ${code})\n${run.output}`);
      const mcp = startMcp({ ...env, code: mine.code });
      try {
        await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
        const starting = mcp.tool("browser_start", { name: "Own relay" });
        await starting;
        const nav = JSON.parse(mcp.text(await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` })));
        assert(nav.title === "CS external form", "the agent works through the own relay: " + JSON.stringify(nav));
        await mcp.tool("browser_stop");
      } finally { mcp.kill(); }
      // This computer, then Over relay: your relay again, with one click.
      const here = await useMode(env, "local");
      assert(here.mode === "local" && /127\.0\.0\.1:3340/.test(here.now), "this computer: " + JSON.stringify(here));
      const again = await useMode(env, "relay");
      assert(again.mode === "relay" && again.now.startsWith(url) && /^In use/.test(again.saved), "back on the saved relay with one click: " + JSON.stringify(again));
    } finally {
      const gone = await removeRelay(env).catch((e) => ({ error: String(e) }));
      if (gone.code) env.code = gone.code;
      relay.kill();
    }
  },

  // A relay that can't be reached (down, or behind a sign-in page): it's
  // used at once, as asked, and the popup says it isn't answering.
  async bad_relay(env) {
    const t = Date.now();
    const mine = await useMode(env, "custom", "https://relay.invalid");
    log(`after ${((Date.now() - t) / 1000).toFixed(1)} s: "${mine.msg}"`);
    assert(Date.now() - t < 8000 && /^Using your relay/.test(mine.msg), "no wait, no switching back: " + mine.msg);
    assert(JSON.stringify(mine.addr).includes("relay.invalid"), "the code names it: " + JSON.stringify(mine.addr));
    const shown = await withPopup(env, () => env.d.waitFor(() => env.d.exec("return !document.getElementById('notice').hidden && /isn't answering/.test(document.getElementById('notice').textContent) && {chip: document.getElementById('chip-text').textContent, notice: document.getElementById('notice').textContent.trim()}"), 30_000, "says it isn't answering"));
    log("shown:", JSON.stringify(shown));
    await withPopup(env, async () => { await sleep(2500); await shot(env, "popup-relay-down"); });
    assert(/not answering/.test(shown.chip), "the chip says so: " + shown.chip);
    const gone = await removeRelay(env);
    env.code = gone.code;
    assert(gone.removed.mode === "relay" && /public, n0/.test(gone.removed.now) && !gone.removed.url, "Remove: the public relay, URL gone: " + JSON.stringify(gone.removed));
  },

  // Started with a dead relay saved (as an older version kept it): say so, one click back.
  async dead_relay_saved(env) {
    await withPopup(env, () => env.d.execAsync("const done = arguments[arguments.length - 1]; chrome.storage.local.remove(['connect', 'myRelay']).then(() => chrome.storage.local.set({ relay: 'https://relay.invalid' })).then(() => done(1))"));
    // Stop the worker, as Chrome does when it's idle; it starts again from storage.
    const workers = (await (await fetch(`http://${env.chrome.debuggerAddress}/json`)).json()).filter((t) => t.type === "service_worker" && t.url.includes(env.chrome.extId));
    assert(workers.length, "found the extension's worker");
    for (const w of workers) await fetch(`http://${env.chrome.debuggerAddress}/json/close/${w.id}`);
    await sleep(1000);
    await withPopup(env, async () => {
      await env.d.waitFor(() => env.d.exec("return !document.getElementById('notice-act').hidden && !document.getElementById('notice').hidden"), 30_000, "the relay warning");
      const mode = await env.d.exec("return document.querySelector('input[name=mode]:checked')?.value");
      assert(mode === "relay", "the old setting reads as Over relay: " + mode);
      log("warning:", (await env.d.exec("return document.getElementById('notice').textContent")).trim().replace(/\s+/g, " "));
      await env.d.exec("document.getElementById('notice-act').click(); return 1");
      await env.d.waitFor(() => env.d.exec("return /run cs relay/.test(document.getElementById('notice').textContent) && document.querySelector('input[name=mode]:checked')?.value === 'local' && /127\\.0\\.0\\.1/.test(document.getElementById('relay-now').textContent)"), 30_000, "on this computer only");
    });
    await removeRelay(env).then((g) => { env.code = g.code; });
  },

  // Agents always have full access to their tab: any command, any page; no Access tab.
  async access(env) {
    await withPopup(env, async () => {
      await env.d.waitFor(() => env.d.exec("return !!document.getElementById('headless')"), 5000, "popup");
      const left = await env.d.exec("return [!!document.getElementById('tab-access'), !!document.getElementById('full-access'), !!document.getElementById('domains')]");
      assert(left.every((x) => !x), "no access settings in the popup: " + left);
    });
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
      await mcp.tool("browser_start", { name: "Access check" });
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      const got = JSON.parse(mcp.text(await mcp.tool("browser_cdp", { method: "Network.getAllCookies" })));
      assert(Array.isArray(got.cookies), "any command, cookies too: " + JSON.stringify(got).slice(0, 100));
      const other = JSON.parse(mcp.text(await mcp.tool("browser_navigate", { url: "https://example.com/" })));
      assert(/Example Domain/.test(other.title), "any site: " + JSON.stringify(other));
      await mcp.tool("browser_stop");
    } finally { mcp.kill(); }
  },

  // A new code: the old one no longer connects.
  async new_code(env) {
    const old = env.code;
    await openPopup(env);
    await env.d.click(await env.d.find("#tab-agent"));
    await env.d.click(await env.d.find("#new-code"));
    await env.d.waitFor(() => env.d.exec(`return document.getElementById('code').value !== ${JSON.stringify(old)} && document.getElementById('code').value.startsWith('csb1.')`), 30_000, "a new code");
    env.code = await env.d.exec("return document.getElementById('code').value");
    await closePopup(env);
    const run = startCs(env, "external.side", { code: old });
    const code = await run.exit(60_000);
    assert(code !== 0 && run.output.includes("wrong connection code"), "the old code is refused:\n" + run.output);
    log("old code ->", (run.output.match(/.*wrong connection code.*/) || [""])[0].trim().slice(0, 120));
  },
};

// ------------------------------------------------------------------- main

const wanted = process.argv.slice(2);
const names = wanted.length ? wanted : Object.keys(cases).filter((n) => n !== "youtube");
for (const n of names) if (!cases[n]) { console.error(`unknown case ${n}`); process.exit(2); }

async function openPopup(env) {
  const h = (await env.d.newTab()).handle;
  await env.d.switchTo(h);
  await env.d.navigate(`chrome-extension://${env.chrome.extId}/popup.html`);
}

async function closePopup(env) {
  await env.d.closeWindow();
  await env.d.switchTo((await env.d.handles())[0]);
}

/** Whether something (the Commonshell app, `cs relay`) already listens on the local relay's port. */
function localRelayUp() {
  return new Promise((r) => { const c = net.connect(3340, "127.0.0.1", () => { c.destroy(); r(true); }); c.on("error", () => r(false)); });
}

const home = fs.mkdtempSync(path.join(os.tmpdir(), "csr-"));
let chrome, driver, d, fixtures;
let failed = 0;
try {
  chrome = await launchChrome({ extensionDir: EXT_DIR, headless: !process.env.CS_HEADED });
  driver = await startChromedriver(CHROMEDRIVER);
  d = await WebDriver.attach(driver.url, chrome.debuggerAddress);
  fixtures = await serveFixtures();
  const env = { chrome, d, fixtures, home, code: null };

  // Out of the box: "This computer", so nothing goes to a relay on the internet.
  const t0 = Date.now();
  await openPopup(env);
  const chipWanted = (await localRelayUp()) ? /Ready/ : /Waiting for Commonshell/; // the open app runs the relay
  const first = await d.waitFor(() => d.exec(`const c = document.getElementById('code').value; return c.startsWith('csb1.') && ${chipWanted}.test(document.getElementById('chip-text').textContent) && {code: c, mode: document.querySelector('input[name=mode]:checked')?.value, chip: document.getElementById('chip-text').textContent}`), 30_000, "the first code");
  assert(first.mode === "local" && first.code.length && !/iroh/.test(atob(first.code.slice(5).replace(/-/g, "+").replace(/_/g, "/"))) && chipWanted.test(first.chip), "starts on this computer only: " + JSON.stringify(first));
  assert(!(await d.exec("return document.getElementById('relay-now').textContent")).includes("n0"), "no public relay");
  await closePopup(env);
  // The cases below use the public relay, as after clicking Anywhere.
  env.code = (await useMode(env, "public")).code;
  await openPopup(env);
  await d.waitFor(() => d.exec("return document.getElementById('code').value.startsWith('csb1.') && /Ready|connected/.test(document.getElementById('chip-text').textContent)"), 60_000, "the connection code");
  env.code = await d.exec("return document.getElementById('code').value");
  const onConnect = await d.exec("const t = document.getElementById('code-connect'); return !document.getElementById('pane-connect').hidden && t.offsetParent !== null && t.value");
  assert(onConnect === env.code, "shows the code on Connect: " + onConnect);
  const setup = await d.exec("return [document.getElementById('client-js').textContent, document.getElementById('client-py').textContent]");
  assert(setup.every((t) => t.includes(env.code)) && setup[0].includes('from "./commonshell-browser.mjs"') && setup[1].includes("from commonshell_browser import BrowserLink"), "has the script clients: " + setup);
  // The one-file download, built by the popup itself (what Download saves).
  await d.exec("window.__bundle = null; import('./bundle.js').then((m) => m.buildBundle(undefined, chrome.runtime.getManifest().version)).then((t) => { window.__bundle = t; }, (e) => { window.__bundle = 'ERR ' + e; }); return 1");
  const bundle = await d.waitFor(() => d.exec("return window.__bundle"), 30_000, "the download");
  assert(bundle.startsWith("#!/usr/bin/env node") && bundle.length > 1_000_000 && bundle.length < 2_000_000, "builds the download: " + bundle.slice(0, 80) + " " + bundle.length);
  assert(await d.exec("return !!document.getElementById('get-bundle')"), "has the Download button");
  env.bundle = path.join(env.home, "commonshell-browser.mjs");
  fs.writeFileSync(env.bundle, bundle);
  log(`download: ${(bundle.length / 1e6).toFixed(2)} MB`);
  const prompt = await d.exec("return document.getElementById('prompt').textContent");
  assert(/commonshell-browser\.mjs/.test(prompt) && prompt.includes("b.tools()") && prompt.includes("b.call(") && prompt.includes("write and run tests"), "shows the prompt: " + prompt);
  const tools = await d.exec("return document.querySelectorAll('#tools li').length");
  assert(tools >= 10, "lists the tools: " + tools);
  log(`code shown in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  await closePopup(env);

  for (const name of names) {
    const t = Date.now();
    console.log(`== ${name}`);
    try {
      // Each case starts without the fixture tabs earlier ones left behind.
      for (const t of await (await fetch(`http://${chrome.debuggerAddress}/json`)).json()) {
        if (t.type === "page" && t.url.startsWith(fixtures.url)) await fetch(`http://${chrome.debuggerAddress}/json/close/${t.id}`);
      }
      await sleep(200);
      await d.switchTo((await d.handles())[0]);
      await cases[name](env);
      console.log(`   ok (${((Date.now() - t) / 1000).toFixed(1)} s)`);
    } catch (e) {
      failed++;
      console.log(`   FAIL: ${e.stack || e}`);
    }
  }
} catch (e) {
  failed = names.length;
  console.log(`setup FAIL: ${e.stack || e}`);
} finally {
  await d?.quit();
  driver?.kill();
  await chrome?.close();
  fixtures?.close();
  await sleep(300);
  fs.rmSync(home, { recursive: true, force: true });
}
console.log(failed ? `${failed} of ${names.length} failed` : `all ${names.length} passed`);
process.exit(failed ? 1 : 0);
