// End-to-end tests for `cs test --target remote`: the real Rust runner, a
// stand-in Mac (crates/cs-web/examples/test_mac.rs: the real pairing and
// session protocols with remote browsers, and the app's live.sock), and the
// real extension in a throwaway Chrome, paired over the end-to-end encrypted
// link. The link goes through the public iroh relays, as it does between two
// computers, so this needs the internet (outbound only; nothing listens on a
// network port here).
//
//   node cs-remote-e2e.mjs [case ...]      (no names: all cases)
//
// Env: CS_CHROMEDRIVER (path, required), CS_CHROME, CS_BIN (default
// target/debug/cs), CS_TEST_MAC (default target/debug/examples/test_mac),
// CS_HEADED=1 to watch.

import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { launchChrome, startChromedriver, WebDriver, sleep } from "./chrome.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const EXT_DIR = path.resolve(HERE, "..");
const ROOT = path.resolve(HERE, "../../..");
const FIXTURES = path.join(HERE, "fixtures");
const CS = process.env.CS_BIN ?? path.join(ROOT, "target/debug/cs");
const TEST_MAC = process.env.CS_TEST_MAC ?? path.join(ROOT, "target/debug/examples/test_mac");
const CHROMEDRIVER = process.env.CS_CHROMEDRIVER;
if (!CHROMEDRIVER) { console.error("set CS_CHROMEDRIVER"); process.exit(2); }
for (const [what, p] of [["cs", CS], ["test_mac", TEST_MAC]]) {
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

// The stand-in Mac: prints "PAIR <code>" once it is on the network.
function startTestMac(dir) {
  const proc = spawn(TEST_MAC, [dir], { stdio: ["ignore", "pipe", "pipe"] });
  let output = "";
  const code = new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error("test_mac printed no pairing code\n" + output)), 60_000);
    proc.stdout.on("data", (d) => {
      output += d;
      const m = /PAIR (\S+)/.exec(output);
      if (m) { clearTimeout(t); resolve(m[1]); }
    });
    proc.stderr.on("data", (d) => { output += d; });
    proc.on("exit", (c) => reject(new Error(`test_mac exited (${c})\n${output}`)));
  });
  return { proc, code, kill: () => proc.kill("SIGINT") };
}

function startCs(env, sideFile, { timeoutSecs = 60, extraArgs = [] } = {}) {
  const args = ["test", env.fixtures.url, "--side", path.join(FIXTURES, sideFile), "--target", "remote", "--no-visual", "--no-reflect", ...extraArgs];
  const proc = spawn(CS, args, {
    env: { ...process.env, COMMONSHELL_HOME: env.macDir, COMMONSHELL_REMOTE_TIMEOUT_SECS: String(timeoutSecs) },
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

// `cs mcp` over stdio, as an agent uses it.
function startMcp(env) {
  const proc = spawn(CS, ["mcp"], { env: { ...process.env, COMMONSHELL_HOME: env.macDir }, stdio: ["pipe", "pipe", "pipe"] });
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
    // remote_browser {action, args}: the tool's content, or throws its error.
    async tool(action, args = {}) {
      const j = await send("tools/call", { name: "remote_browser", arguments: { action, args } });
      const r = j.result;
      if (!r || r.isError) throw new Error(`${action}: ${JSON.stringify(j).slice(0, 400)}\n${err}`);
      return r;
    },
    kill: () => proc.kill(),
  };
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

async function waitConnectPage(env, run) {
  const page = await CdpPage.find(env, connectPrefix(env), 30_000, run);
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
    assert(title.includes('Commonshell on "Test Mac"') && title.includes("External form"), "asks for the Mac and test by name: " + title);
    const body = await page.eval("document.body.innerText");
    assert(/end-to-end encrypted/.test(body), "says the link is encrypted: " + body);
    await allowNewTab(page);
    const code = await run.exit();
    log(run.output.trim().split("\n").slice(-4).join("\n    "));
    assert(code === 0, `cs test passed (exit ${code})\n${run.output}`);
    await env.d.switchToUrl((x) => x.startsWith(env.fixtures.url), 10_000);
    const h = await env.d.exec("return document.getElementById('h').textContent");
    assert(h === "Saved bob l", "the page shows the run's work: " + h);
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
    assert(/no paired Mac is waiting/.test(why), "refused: " + why);
    await d.closeWindow();
    await d.switchTo((await d.handles())[0]);
    log("forged ->", why);
  },
  // Screenshot and video of the approved tab through `cs mcp` remote_browser.
  async mcp_capture(env) {
    const mcp = startMcp(env);
    try {
      await mcp.send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "e2e", version: "1" } });
      const listed = JSON.parse((await mcp.tool("list")).content[0].text);
      assert(JSON.stringify(listed).includes("Chrome on"), "lists the browser: " + JSON.stringify(listed));
      const starting = mcp.tool("start", { name: "Capture check" });
      await allowNewTab(await waitConnectPage(env));
      const started = (await starting).structuredContent;
      assert(started.started === true, "started: " + JSON.stringify(started));
      await mcp.tool("navigate", { url: `${env.fixtures.url}/form.html` });
      const shot = await mcp.tool("screenshot");
      const img = shot.content.find((c) => c.type === "image");
      assert(img?.mimeType === "image/png" && img.data.length > 1000, "returns a PNG");
      const shotPath = JSON.parse(shot.content.find((c) => c.type === "text").text).path;
      assert(fs.readFileSync(shotPath).subarray(1, 4).toString() === "PNG", "saves the PNG: " + shotPath);
      await mcp.tool("record_start", { fps: 5 });
      await sleep(3000);
      const rec = (await mcp.tool("record_stop")).structuredContent;
      assert(rec.frames >= 3 && fs.statSync(rec.video).size > 1000, "saves a video: " + JSON.stringify(rec));
      log(`screenshot ${shotPath}; video ${rec.frames} frames in ${rec.seconds.toFixed(1)} s -> ${rec.video}`);
      const stopped = (await mcp.tool("stop")).structuredContent;
      assert(stopped.stopped === true, "stops");
      const after = await mcp.send("tools/call", { name: "remote_browser", arguments: { action: "screenshot" } });
      assert(after.result?.isError && /no run is open/.test(JSON.stringify(after)), "no run after stop");
    } finally {
      mcp.kill();
    }
  },
};

// ------------------------------------------------------------------- main

const wanted = process.argv.slice(2);
const names = wanted.length ? wanted : Object.keys(cases);
for (const n of names) if (!cases[n]) { console.error(`unknown case ${n}`); process.exit(2); }

// Short path: live.sock must fit macOS's 104-byte Unix socket limit.
const macDir = fs.mkdtempSync("/tmp/csr-");
let chrome, driver, d, fixtures, mac;
let failed = 0;
try {
  mac = startTestMac(macDir);
  const code = await mac.code;
  chrome = await launchChrome({ extensionDir: EXT_DIR, headless: !process.env.CS_HEADED });
  driver = await startChromedriver(CHROMEDRIVER);
  d = await WebDriver.attach(driver.url, chrome.debuggerAddress);
  fixtures = await serveFixtures();

  // Pair through the popup page, as the person does.
  const t0 = Date.now();
  const popup = (await d.newTab()).handle;
  await d.switchTo(popup);
  await d.navigate(`chrome-extension://${chrome.extId}/popup.html`);
  await d.type(await d.find("#pair-code"), code);
  await d.click(await d.find("#pair"));
  await d.waitFor(() => d.exec("return /Paired with/.test(document.getElementById('pair-status').textContent) || /Could not/.test(document.getElementById('pair-status').textContent)"), 60_000, "pairing")
    .catch(async (e) => { throw new Error(`${e.message}; status: ${await d.exec("return document.getElementById('pair-status').textContent + ' | code length ' + document.getElementById('pair-code').value.length")}`); });
  const paired = await d.exec("return document.getElementById('pair-status').textContent");
  assert(paired.includes('Paired with "Test Mac"'), paired);
  await d.waitFor(() => d.exec("return !!document.querySelector('#macs .state-online')"), 60_000, "the link to come up");
  log(`paired and online in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  await d.closeWindow();
  await d.switchTo((await d.handles())[0]);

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
      await cases[name]({ chrome, d, fixtures, macDir });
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
  mac?.kill();
  await sleep(300);
  fs.rmSync(macDir, { recursive: true, force: true });
}
console.log(failed ? `${failed} of ${names.length} failed` : `all ${names.length} passed`);
process.exit(failed ? 1 : 0);
