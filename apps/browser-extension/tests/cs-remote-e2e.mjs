// End-to-end tests for the Commonshell Browser Link: the real extension in a
// throwaway Chrome, reached with the connection code from its popup over the
// end-to-end encrypted link, by the real Rust runner (`cs test --target
// remote --browser <code>`) and by the MCP server agents use
// (apps/browser-mcp). The link goes through the public iroh relays, as it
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
import { fileURLToPath } from "node:url";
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
      const name = path.basename(new URL(req.url, "http://x").pathname) || "form.html";
      const file = path.join(FIXTURES, name);
      if (!name.endsWith(".html") || !fs.existsSync(file)) { res.writeHead(404); res.end("not found"); return; }
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      res.end(fs.readFileSync(file));
    });
    srv.listen(0, "127.0.0.1", () => resolve({ url: `http://127.0.0.1:${srv.address().port}`, close: () => srv.close() }));
  });
}

// ssh: { host, cs, fixtures }: run cs on that computer instead, over ssh,
// with this computer's relay (127.0.0.1:3340) forwarded to it (ssh -R).
function startCs(env, sideFile, { timeoutSecs = 60, code = env.code, ssh, forward = true } = {}) {
  const side = ssh ? `${ssh.fixtures}/${sideFile}` : path.resolve(FIXTURES, sideFile);
  const args = ["test", env.fixtures.url, "--side", side, "--target", "remote", "--browser", code, "--no-visual", "--no-reflect"];
  const q = (a) => `'${String(a).replace(/'/g, "'\\''")}'`;
  const proc = ssh
    ? spawn("ssh", ["-o", "BatchMode=yes", ...(forward ? ["-o", "ExitOnForwardFailure=yes", "-R", "127.0.0.1:3340:127.0.0.1:3340"] : []), ssh.host,
        `h=$(mktemp -d) && COMMONSHELL_HOME=$h COMMONSHELL_REMOTE_TIMEOUT_SECS=${timeoutSecs} ${ssh.cs} ${args.map(q).join(" ")}; r=$?; rm -rf "$h"; exit $r`], { stdio: ["ignore", "pipe", "pipe"] })
    : spawn(CS, args, {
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
    await env.d.exec(`document.getElementById('copied').textContent = '';
      ${url !== undefined ? `document.querySelector('input[value=custom]').click(); document.getElementById('relay-url').value = ${JSON.stringify(url)}; document.getElementById('relay-url').dispatchEvent(new Event('input')); document.getElementById('relay-save').click();`
        : `document.querySelector('input[value=${mode}]').click();`} return 1`);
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

// Remove my relay (and so, back to the public relay).
async function removeRelay(env) {
  return withPopup(env, async () => {
    const before = await env.d.exec("return document.getElementById('code').value");
    await env.d.waitFor(() => env.d.exec("return !document.getElementById('relay-remove').hidden || !document.getElementById('relay-url').value"), 10_000, "Remove shown");
    if (await env.d.exec("return document.getElementById('relay-remove').hidden")) return popupState(env);
    await env.d.exec("document.querySelector('input[value=custom]').checked || document.querySelector('input[value=custom]').click(); document.getElementById('relay-remove').click(); return 1");
    await env.d.waitFor(() => env.d.exec("return /Using|Could not/.test(document.getElementById('copied').textContent)"), 20_000, "removed");
    await env.d.waitFor(() => env.d.exec(`const c = document.getElementById('code').value; return /public, n0/.test(document.getElementById('relay-now').textContent) && c !== ${JSON.stringify(before)}`), 30_000, "on the public relay").catch(() => {});
    return popupState(env);
  });
}

const connectPrefix = (env) => `chrome-extension://${env.chrome.extId}/connect.html`;

// The extension opens its Allow page itself, and chromedriver doesn't list
// chrome-extension:// tabs it didn't open, so drive that page over CDP.
class CdpPage {
  static async find(env, prefix, ms = 30_000, run) {
    const deadline = Date.now() + ms;
    for (;;) {
      const targets = await (await fetch(`http://${env.chrome.debuggerAddress}/json`)).json();
      const t = targets.find((x) => x.type === "page" && x.url.startsWith(prefix));
      if (t) {
        const p = new CdpPage(env, t);
        await p.open();
        return p;
      }
      if (Date.now() > deadline) throw new Error("the extension never opened its Allow page\n" + (run?.output ?? ""));
      await sleep(250);
    }
  }
  constructor(env, t) { this.env = env; this.t = t; this.url = t.url; this.n = 0; this.waiting = new Map(); }
  open() {
    this.ws = new WebSocket(this.t.webSocketDebuggerUrl);
    this.ws.onmessage = (m) => {
      const j = JSON.parse(m.data);
      const w = this.waiting.get(j.id);
      if (w) { this.waiting.delete(j.id); w(j); }
    };
    return new Promise((r) => { this.ws.onopen = r; });
  }
  async eval(expression) {
    const id = ++this.n;
    const reply = new Promise((r) => this.waiting.set(id, r));
    this.ws.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, returnByValue: true, awaitPromise: true } }));
    const j = await reply;
    if (j.result?.exceptionDetails) throw new Error(JSON.stringify(j.result.exceptionDetails).slice(0, 300));
    return j.result?.result?.value;
  }
  async waitFor(expression, ms, what) {
    const deadline = Date.now() + ms;
    for (;;) {
      try { if (await this.eval(expression)) return; } catch {}
      if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
      await sleep(150);
    }
  }
  async gone(ms = 10_000) {
    const deadline = Date.now() + ms;
    for (;;) {
      const targets = await (await fetch(`http://${this.env.chrome.debuggerAddress}/json`)).json();
      if (!targets.some((x) => x.id === this.t.id)) return;
      if (Date.now() > deadline) throw new Error("the connect tab didn't close");
      await sleep(150);
    }
  }
  async close() {
    try { this.ws.close(); } catch {}
    await fetch(`http://${this.env.chrome.debuggerAddress}/json/close/${this.t.id}`);
  }
}

async function waitConnectPage(env, run, ms = 30_000) {
  const page = await CdpPage.find(env, connectPrefix(env), ms, run);
  await page.waitFor("!document.getElementById('ask').hidden || !document.getElementById('message').hidden", 5000, "connect page");
  return page;
}

async function allowNewTab(page) {
  await page.eval("document.getElementById('tab-new').click()");
  await page.waitFor("!document.getElementById('allow').disabled", 3000, "Allow enabled");
  await page.eval("document.getElementById('allow').click()");
  await page.gone();
}

const cases = {
  async pass(env) {
    const run = startCs(env, "external.side");
    const page = await waitConnectPage(env, run);
    const title = await page.eval("document.getElementById('ask-title').textContent");
    assert(title.includes('"Commonshell"') && title.includes("External form"), "names who asks and the test: " + title);
    const body = await page.eval("document.body.innerText");
    assert(/end-to-end encrypted/.test(body), "says the link is encrypted: " + body);
    await allowNewTab(page);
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

  async deny(env) {
    const run = startCs(env, "external.side");
    const page = await waitConnectPage(env, run);
    await page.waitFor("!document.getElementById('deny').disabled", 3000, "Deny enabled");
    await page.eval("document.getElementById('deny').click()");
    const code = await run.exit(30_000);
    assert(code !== 0 && run.output.includes("denied the test run"), "says denied:\n" + run.output);
    await page.close();
    log("deny ->", run.output.trim().split("\n").pop());
  },

  async page_closed(env) {
    const run = startCs(env, "external.side");
    const page = await waitConnectPage(env, run);
    const started = Date.now();
    await page.close();
    const code = await run.exit(30_000);
    assert(code !== 0 && run.output.includes("closed the Allow page without answering"), "closing the Allow page ends the wait:\n" + run.output);
    assert(Date.now() - started < 15_000, "at once, not on the timeout");
    log("page closed ->", run.output.trim().split("\n").pop());
  },

  async tab_closed(env) {
    const run = startCs(env, "external-slow.side");
    await allowNewTab(await waitConnectPage(env, run));
    await env.d.switchToUrl((x) => x.startsWith(env.fixtures.url), 15_000);
    await sleep(1000);
    await env.d.closeWindow();
    await env.d.switchTo((await env.d.handles())[0]);
    const code = await run.exit(30_000);
    assert(code !== 0 && run.output.includes("Chrome ended the test run: tab closed"), "says the tab closed:\n" + run.output);
    log("tab closed ->", (run.output.match(/.*Chrome ended.*/) || [""])[0].trim().slice(0, 140));
  },

  // A page (or local program) can't forge a remote request: the worker checks
  // that a paired Mac is waiting for exactly this run.
  async forged(env) {
    const { d } = env;
    const h = (await d.newTab()).handle;
    await d.switchTo(h);
    await d.navigate(`${connectPrefix(env)}?nonce=${"n".repeat(24)}`);
    await d.waitFor(() => d.exec("return !document.getElementById('message').hidden"), 5000, "refused");
    const why = await d.exec("return document.getElementById('message').textContent");
    assert(/no connected agent is waiting/.test(why), "refused: " + why);
    await d.closeWindow();
    await d.switchTo((await d.handles())[0]);
    log("forged ->", why);
  },
  // An agent through the MCP server: Allow, then drive, screenshot and record the tab.
  async mcp(env) {
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
      const tools = (await mcp.send("tools/list", {})).result.tools.map((t) => t.name);
      assert(tools.includes("browser_snapshot") && tools.includes("browser_record_stop"), "lists tools: " + tools);
      const starting = mcp.tool("browser_start", { name: "Capture check" });
      const page = await waitConnectPage(env);
      const title = await page.eval("document.getElementById('ask-title').textContent");
      assert(title.includes('"E2E agent"') && title.includes("Capture check"), "names the agent and the session: " + title);
      await allowNewTab(page);
      await starting;
      await openPopup(env);
      await env.d.waitFor(() => env.d.exec("return /E2E agent from 1 device/.test(document.getElementById('agents').textContent)"), 5000, "the popup names the agent")
        .catch(async (e) => { throw new Error(e.message + ": " + await env.d.exec("return document.getElementById('agents').textContent")); });
      await closePopup(env);
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      await mcp.tool("browser_press_key", { key: "Shift" });
      const shown = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "document.getElementById('__cs_run')?.shadowRoot.textContent ?? ''" }))).value;
      assert(shown.includes("E2E agent: press Shift"), "the page shows what the agent does: " + shown);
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
      const h = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "document.getElementById('h').textContent" }))).value;
      assert(h === "Saved ana s", "typed, clicked and saved: " + h);
      await mcp.tool("browser_type", { selector: "#enter", text: "go", submit: true });
      const entered = JSON.parse(mcp.text(await mcp.tool("browser_evaluate", { expression: "document.getElementById('entered').textContent" }))).value;
      assert(entered === "Entered go", "submit presses Enter: " + entered);
      const shot = await mcp.tool("browser_screenshot");
      const img = shot.content.find((c) => c.type === "image");
      assert(img?.mimeType === "image/png" && img.data.length > 1000, "returns a PNG");
      const shotPath = mcp.text(shot).replace(/^Saved /, "");
      assert(fs.readFileSync(shotPath).subarray(1, 4).toString() === "PNG", "saves the PNG: " + shotPath);
      await sleep(1500);
      const rec = JSON.parse(mcp.text(await mcp.tool("browser_record_stop")));
      assert(rec.frames >= 3 && fs.statSync(rec.video).size > 1000, "saves a video: " + JSON.stringify(rec));
      log(`video ${rec.frames} frames in ${rec.seconds} s -> ${path.basename(rec.video)}`);
      assert(JSON.parse(mcp.text(await mcp.tool("browser_stop"))).stopped, "stops");
    } finally {
      mcp.kill();
    }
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
      await allowNewTab(await waitConnectPage(env, run));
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
      await allowNewTab(await waitConnectPage(env));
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
      await allowNewTab(await waitConnectPage(env, run));
      const code = await run.exit();
      assert(code === 0, `the recorded .side passes (exit ${code})\n${run.output}`);
    } finally {
      mcp.kill();
    }
  },

  // "On this computer": the code names the relay on 127.0.0.1; cs test starts
  // it itself, and `cs relay` keeps it up for an MCP agent.
  async local(env) {
    const busy = await new Promise((r) => { const c = net.connect(3340, "127.0.0.1", () => { c.destroy(); r(true); }); c.on("error", () => r(false)); });
    if (busy) { log("skip: something already listens on 127.0.0.1:3340"); return; }
    try {
      const mine = await useMode(env, "local");
      assert(/^Using this computer only/.test(mine.msg), "switches: " + mine.msg);
      assert(mine.code !== env.code && JSON.stringify(mine.addr).includes("127.0.0.1:3340"), "the code names the local relay: " + JSON.stringify(mine.addr));
      assert(/Waiting for cs relay/.test(mine.chip), "waits for cs relay: " + mine.chip);
      const run = startCs(env, "external.side", { code: mine.code });
      await allowNewTab(await waitConnectPage(env, run));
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
          await allowNewTab(await waitConnectPage(env));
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

  // A dev desktop (CS_SSH_HOST, cs at CS_SSH_CS) runs the test in this
  // computer's Chrome with no relay on the internet: "On this computer", and
  // ssh -R forwards the relay here (127.0.0.1:3340) to the dev desktop's 127.0.0.1:3340.
  async dev_desktop(env) {
    const host = process.env.CS_SSH_HOST;
    // Absolute paths there (they're quoted, so ~ isn't expanded).
    if (!host || !process.env.CS_SSH_CS || !process.env.CS_SSH_FIXTURES) { log("skip: set CS_SSH_HOST, CS_SSH_CS (cs there) and CS_SSH_FIXTURES (this tests/fixtures there)"); return; }
    const ssh = { host, cs: process.env.CS_SSH_CS, fixtures: process.env.CS_SSH_FIXTURES };
    const relay = spawn(CS, ["relay"], { stdio: ["ignore", "pipe", "pipe"] });
    try {
      await sleep(500);
      const mine = await useMode(env, "remote");
      assert(/^Using this computer over SSH/.test(mine.msg), "SSH mode: " + mine.msg);
      // The popup remembers the host and puts it in the ssh command.
      await withPopup(env, () => env.d.exec(`const i = document.getElementById('ssh-host'); i.value = ${JSON.stringify(host)}; i.dispatchEvent(new Event('input')); return 1`));
      const cmd = await withPopup(env, () => env.d.waitFor(() => env.d.exec("return document.getElementById('ssh-host').value && document.getElementById('ssh-cmd').textContent"), 5_000, "the remembered host"));
      assert(cmd === `ssh -R 127.0.0.1:3340:127.0.0.1:3340 ${host}`, "the ssh command names the remembered host: " + cmd);
      await withPopup(env, () => shot(env, "popup-ssh-host"));
      assert(JSON.stringify(mine.addr).includes("127.0.0.1:3340") && !/iroh\.link/.test(JSON.stringify(mine.addr)), "the code names only the relay here: " + JSON.stringify(mine.addr));
      const t = Date.now();
      const run = startCs(env, "external.side", { code: mine.code, ssh, timeoutSecs: 90 });
      await allowNewTab(await waitConnectPage(env, run, 60_000));
      const code = await run.exit(180_000);
      log(`on ${host} in ${((Date.now() - t) / 1000).toFixed(1)} s:`, run.output.split("\n").filter((l) => /PASS|FAIL/.test(l)).join(" | "));
      assert(code === 0, `cs test on the dev desktop passes (exit ${code})\n${run.output}`);
    } finally {
      relay.kill();
      const pub = await useMode(env, "public").catch(() => ({}));
      if (pub.code) env.code = pub.code;
    }
  },

  // Over SSH → Connect: the extension opens the tunnel itself (through the
  // Commonshell helper); cs on that host connects with nothing else running.
  async ssh_connect(env) {
    const host = process.env.CS_SSH_HOST;
    if (!host || !process.env.CS_SSH_CS || !process.env.CS_SSH_FIXTURES) { log("skip: set CS_SSH_HOST, CS_SSH_CS and CS_SSH_FIXTURES"); return; }
    const ssh = { host, cs: process.env.CS_SSH_CS, fixtures: process.env.CS_SSH_FIXTURES };
    const tunnelText = () => env.d.exec("return document.getElementById('tunnel-state').textContent");
    try {
      // A host that doesn't exist: a clear error, nothing left running.
      await withPopup(env, async () => {
        await env.d.exec("document.querySelector('input[value=remote]').click(); return 1");
        await env.d.waitFor(() => env.d.exec("return !document.querySelector('.mode-more[data-for=remote]').hidden"), 10_000, "Over SSH shown");
        await env.d.exec("const i = document.getElementById('ssh-host'); i.value = 'no-such-host.invalid'; i.dispatchEvent(new Event('input')); document.getElementById('tunnel-go').click(); return 1");
        const t = await env.d.waitFor(async () => { const t = await tunnelText(); return /Couldn't/.test(t) && t; }, 40_000, "the tunnel error");
        log("bad host:", t);
        assert(/no-such-host|resolve|not known/i.test(t), "says the host isn't found: " + t);
      });
      // The real host: Connect, and the tunnel opens.
      const t0 = Date.now();
      const code = await withPopup(env, async () => {
        await env.d.exec(`const i = document.getElementById('ssh-host'); i.value = ${JSON.stringify(host)}; i.dispatchEvent(new Event('input')); document.getElementById('tunnel-go').click(); return 1`);
        const t = await env.d.waitFor(async () => { const t = await tunnelText(); return /Tunnel open|Couldn't/.test(t) && t; }, 60_000, "the tunnel");
        assert(/Tunnel open/.test(t), "the tunnel opens: " + t);
        log(`tunnel open in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
        assert((await env.d.exec("return document.getElementById('tunnel-go').textContent")) === "Disconnect", "the button says Disconnect");
        await env.d.waitFor(() => env.d.exec("return /Ready|connected/.test(document.getElementById('chip-text').textContent)"), 20_000, "Ready");
        await shot(env, "popup-ssh-connected");
        return env.d.exec("return document.getElementById('code').value");
      });
      assert(JSON.stringify(JSON.parse(Buffer.from(code.slice(5), "base64url")).addr).includes("127.0.0.1:3340"), "the code names the relay here");
      // cs there, with no ssh -R of its own and no cs relay here.
      const run = startCs(env, "external.side", { code, ssh, forward: false, timeoutSecs: 90 });
      await allowNewTab(await waitConnectPage(env, run, 60_000));
      const exit = await run.exit(180_000);
      log(`on ${host}:`, run.output.split("\n").filter((l) => /PASS|FAIL/.test(l)).join(" | "));
      assert(exit === 0, `cs test there passes through the extension's tunnel (exit ${exit})\n${run.output}`);
      // Disconnect: the tunnel closes.
      await withPopup(env, async () => {
        await env.d.exec("document.getElementById('tunnel-go').click(); return 1");
        await env.d.waitFor(async () => (await env.d.exec("return document.getElementById('tunnel-go').textContent")) === "Connect", 10_000, "Connect again");
      });
      await sleep(1000);
      const left = spawnSync("pgrep", ["-f", `ssh -v -N .*${host}`], { encoding: "utf8" }).stdout.trim();
      assert(!left, "no ssh left after Disconnect: " + left);
    } finally {
      await withPopup(env, () => env.d.exec("document.getElementById('tunnel-go').textContent === 'Disconnect' && document.getElementById('tunnel-go').click(); return 1")).catch(() => {});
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
      await allowNewTab(await waitConnectPage(env, run));
      const code = await run.exit();
      assert(code === 0, `cs test passes through the own relay (exit ${code})\n${run.output}`);
      const mcp = startMcp({ ...env, code: mine.code });
      try {
        await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
        const starting = mcp.tool("browser_start", { name: "Own relay" });
        await allowNewTab(await waitConnectPage(env));
        await starting;
        const nav = JSON.parse(mcp.text(await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` })));
        assert(nav.title === "CS external form", "the agent works through the own relay: " + JSON.stringify(nav));
        await mcp.tool("browser_stop");
      } finally { mcp.kill(); }
      // Public, then back: the saved relay stays saved (one click).
      const pub = await useMode(env, "public");
      assert(/public, n0/.test(pub.now) && pub.saved === "Saved; not in use.", "public, with the relay kept: " + JSON.stringify(pub));
      const again = await useMode(env, "custom");
      assert(again.now.startsWith(url), "back on the saved relay with one click: " + again.now);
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
    assert(/public, n0/.test(gone.now) && gone.mode === "public" && !gone.url, "Remove: back on the public relay, URL gone: " + JSON.stringify(gone));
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
      assert(mode === "custom", "the old setting reads as My relay: " + mode);
      log("warning:", (await env.d.exec("return document.getElementById('notice').textContent")).trim().replace(/\s+/g, " "));
      await env.d.exec("document.getElementById('notice-act').click(); return 1");
      await env.d.waitFor(() => env.d.exec("return /Ready|connected/.test(document.getElementById('chip-text').textContent) && document.getElementById('notice').hidden && /public, n0/.test(document.getElementById('relay-now').textContent)"), 30_000, "back on the public relays");
      env.code = await env.d.exec("return document.getElementById('code').value");
    });
    await removeRelay(env).then((g) => { env.code = g.code; });
  },

  // Allowed sites and Full access, set in the popup, apply to a live session.
  async access(env) {
    const set = async (fullAccess, domains) => {
      await openPopup(env);
      await env.d.waitFor(() => env.d.exec("return !!document.getElementById('domains')"), 5000, "popup");
      await env.d.exec(`document.getElementById('full-access').checked = ${fullAccess}; document.getElementById('domains').value = ${JSON.stringify(domains)}; document.getElementById('save-access').click();`);
      await env.d.waitFor(() => env.d.exec("return /Saved/.test(document.getElementById('copied').textContent)"), 5000, "saved");
      const said = await env.d.exec("return document.getElementById('copied').textContent");
      await closePopup(env);
      return said;
    };
    const mcp = startMcp(env);
    try {
      log(await set(false, "127.0.0.1, *.example.org"));
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "E2E agent", version: "1" } });
      const starting = mcp.tool("browser_start", { name: "Access check" });
      const page = await waitConnectPage(env);
      const sites = await page.eval("document.getElementById('sites').textContent");
      assert(sites.includes("127.0.0.1") && sites.includes("example.org"), "the Allow page names the sites: " + sites);
      await allowNewTab(page);
      const started = JSON.parse(mcp.text(await starting));
      assert(started.full_access === false && started.allowed_sites.includes("127.0.0.1"), "the agent is told: " + JSON.stringify(started));
      await mcp.tool("browser_navigate", { url: `${env.fixtures.url}/form.html` });
      const off = await mcp.send("tools/call", { name: "browser_navigate", arguments: { url: "https://example.com/" } });
      assert(off.result.isError && /not allowed url.*allowed sites/.test(mcp.text(off.result)), "another site is refused: " + mcp.text(off.result));
      const cookies = await mcp.send("tools/call", { name: "browser_cdp", arguments: { method: "Network.getAllCookies" } });
      assert(cookies.result.isError && /Full access/.test(mcp.text(cookies.result)), "cookies need full access: " + mcp.text(cookies.result));
      log(await set(true, "127.0.0.1"));
      const got = JSON.parse(mcp.text(await mcp.tool("browser_cdp", { method: "Network.getAllCookies" })));
      assert(Array.isArray(got.cookies), "full access: any command: " + JSON.stringify(got).slice(0, 100));
      // Narrowing the sites ends a session that's outside them.
      await set(true, "example.org");
      await sleep(500);
      const after = await mcp.send("tools/call", { name: "browser_snapshot", arguments: {} });
      assert(after.result.isError && /forbidden url/.test(mcp.text(after.result)), "ended: " + mcp.text(after.result));
    } finally {
      mcp.kill();
      await set(false, "").catch(() => {});
    }
  },

  // A new code: the old one no longer connects.
  async new_code(env) {
    const old = env.code;
    await openPopup(env);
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
const names = wanted.length ? wanted : Object.keys(cases);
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

const home = fs.mkdtempSync(path.join(os.tmpdir(), "csr-"));
let chrome, driver, d, fixtures;
let failed = 0;
try {
  chrome = await launchChrome({ extensionDir: EXT_DIR, headless: !process.env.CS_HEADED, nativeHost: CS });
  driver = await startChromedriver(CHROMEDRIVER);
  d = await WebDriver.attach(driver.url, chrome.debuggerAddress);
  fixtures = await serveFixtures();
  const env = { chrome, d, fixtures, home, code: null };

  // The code, from the popup, as the person copies it.
  const t0 = Date.now();
  await openPopup(env);
  await d.waitFor(() => d.exec("return document.getElementById('code').value.startsWith('csb1.') && /Ready|connected/.test(document.getElementById('chip-text').textContent)"), 60_000, "the connection code");
  env.code = await d.exec("return document.getElementById('code').value");
  const setup = await d.exec("return document.getElementById('setup-claude').textContent");
  assert(setup.includes(env.code) && setup.includes("npx -y commonshell-browser-mcp"), "has the server setup: " + setup);
  const prompt = await d.exec("return document.getElementById('prompt').textContent");
  assert(prompt.includes("commonshell-browser-mcp") && prompt.includes("write and run tests"), "shows the prompt: " + prompt);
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
