// End-to-end tests for `cs test --target external`: the real Rust runner,
// the real extension, a throwaway Chrome. Automates tests/manual-cs-test.md.
//
//   node cs-test-e2e.mjs [case ...]      (no names: all cases)
//
// Each case starts its own Chrome (new temporary --user-data-dir, extension
// loaded with Extensions.loadUnpacked, see chrome.mjs), its own chromedriver
// and a fixture server on 127.0.0.1, then runs `cs test --target external`
// with COMMONSHELL_HOME in a temp folder and an injected opener
// (COMMONSHELL_EXTERNAL_OPENER) that hands the connect URL to this script,
// which opens it in the test Chrome and clicks Allow (or Deny) through
// chromedriver. Never the person's Chrome, profile or Commonshell app.
//
// Env: CS_CHROMEDRIVER (path, required), CS_CHROME, CS_BIN (default
// target/debug/cs), CS_HEADED=1 to watch.

import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { launchChrome, startChromedriver, WebDriver, sleep } from "./chrome.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const EXT_DIR = path.resolve(HERE, "..");
const ROOT = path.resolve(HERE, "../../..");
const FIXTURES = path.join(HERE, "fixtures");
const CS = process.env.CS_BIN ?? path.join(ROOT, "target/debug/cs");
const CHROMEDRIVER = process.env.CS_CHROMEDRIVER;
if (!CHROMEDRIVER) { console.error("set CS_CHROMEDRIVER"); process.exit(2); }
if (!fs.existsSync(CS)) { console.error(`no cs binary at ${CS} (cargo build -p cs-cli, or set CS_BIN)`); process.exit(2); }

function assert(cond, msg) { if (!cond) throw new Error("assertion failed: " + msg); }
const log = (...a) => console.log("   ", ...a);

// ------------------------------------------------------------- fixtures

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

// ----------------------------------------------------------- cs test run

// Start `cs test --target external`; the opener writes the connect URL to a file.
function startCs(env, sideFile, { timeoutSecs = 60, extraArgs = [] } = {}) {
  const urlFile = path.join(env.tmp, `url-${Date.now()}-${Math.random().toString(36).slice(2)}`);
  const opener = path.join(env.tmp, "opener.sh");
  fs.writeFileSync(opener, '#!/bin/sh\nprintf "%s" "$1" > "$CS_E2E_URL_FILE"\n', { mode: 0o755 });
  const args = ["test", env.fixtures.url, "--side", path.join(FIXTURES, sideFile), "--target", "external", "--no-visual", "--no-reflect", ...extraArgs];
  const proc = spawn(CS, args, {
    env: {
      ...process.env,
      COMMONSHELL_HOME: env.home,
      COMMONSHELL_EXTERNAL_OPENER: opener,
      COMMONSHELL_EXTERNAL_TIMEOUT_SECS: String(timeoutSecs),
      CS_E2E_URL_FILE: urlFile,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let output = "";
  proc.stdout.on("data", (d) => { output += d; });
  proc.stderr.on("data", (d) => { output += d; });
  const done = new Promise((resolve) => proc.on("exit", (code) => resolve(code)));
  return {
    proc,
    get output() { return output; },
    async connectUrl(ms = 15_000) {
      const deadline = Date.now() + ms;
      while (!fs.existsSync(urlFile) || !fs.readFileSync(urlFile, "utf8")) {
        if (Date.now() > deadline) throw new Error("cs never opened a connect URL\n" + output);
        if (proc.exitCode != null) throw new Error("cs exited before opening a connect URL\n" + output);
        await sleep(100);
      }
      return fs.readFileSync(urlFile, "utf8");
    },
    async exit(ms = 90_000) {
      const t = sleep(ms).then(() => "timeout");
      const r = await Promise.race([done, t]);
      if (r === "timeout") { proc.kill("SIGKILL"); throw new Error("cs test didn't finish\n" + output); }
      return r;
    },
  };
}

// Open the connect URL in a new tab of the test Chrome.
async function openConnect(env, url) {
  const { d } = env;
  const u = new URL(url);
  assert(u.protocol === "chrome-extension:" && u.host === env.chrome.extId && u.pathname === "/connect.html", "connect URL: " + url);
  const relay = new URL(u.searchParams.get("relay"));
  assert(relay.protocol === "ws:" && relay.hostname === "127.0.0.1" && /^\/ext\/[0-9a-f-]{36}$/.test(relay.pathname), "relay: " + relay);
  assert(/^[A-Za-z0-9_-]{16,128}$/.test(u.searchParams.get("nonce")), "nonce");
  const h = (await d.newTab()).handle;
  await d.switchTo(h);
  await d.navigate(url);
  await d.waitFor(() => d.exec("return !document.getElementById('ask').hidden"), 5000, "approval form");
  return { tab: h, run: u.searchParams.get("run"), relay };
}

// Pick "New tab" (or a tab whose URL starts with `pick`) and click Allow.
async function allow(env, pick = "new") {
  const { d } = env;
  const value = await d.exec(`
    const want = arguments[0];
    const items = [...document.querySelectorAll('input[name="tab"]')].map(i => ({ v: i.value, url: i.closest('label').querySelector('.muted').textContent }));
    const hit = want === "new" ? items.find(i => i.v === "new") : items.find(i => i.v !== "new" && i.url.startsWith(want));
    return hit ? hit.v : null;`, [pick]);
  assert(value, `tab ${pick} is offered`);
  await d.click(await d.find(`#tab-${value}`));
  await d.waitFor(() => d.exec("return !document.getElementById('allow').disabled"), 3000, "Allow enabled");
  const connectTab = await d.cmd("GET", "/window");
  await d.click(await d.find("#allow"));
  await d.waitFor(async () => !(await d.handles()).includes(connectTab), 5000, "connect tab to close");
  await d.switchTo((await d.handles())[0]);
}

// Switch to the tab showing the fixture page; returns its handle.
async function fixtureTab(env) {
  return env.d.switchToUrl((u) => u.startsWith(env.fixtures.url), 10_000);
}

// ------------------------------------------------------------------ cases

const cases = {
  async pass(env) {
    const run = startCs(env, "external.side");
    const { run: name, relay } = await openConnect(env, await run.connectUrl());
    assert(name === "External form", "run name shown: " + name);
    await allow(env, "new");
    // One connection per run: the listener is closed once the extension is in.
    await sleep(300);
    const refused = await new Promise((resolve) => {
      const sock = net.connect(Number(relay.port), "127.0.0.1");
      sock.once("connect", () => { sock.destroy(); resolve(false); });
      sock.once("error", () => resolve(true));
    });
    assert(refused, "the relay port takes no second connection");
    const code = await run.exit();
    log(run.output.trim().split("\n").slice(-6).join("\n    "));
    assert(code === 0, `cs test passed (exit ${code})\n${run.output}`);
    assert(/pass/i.test(run.output), "report says pass");
    // The tab stays, with the work done in it.
    await fixtureTab(env);
    const h = await env.d.exec("return document.getElementById('h').textContent");
    assert(h === "Saved bob l", "the page shows the run's work: " + h);
    log("fixture tab after the run:", h);
  },

  async deny(env) {
    const run = startCs(env, "external.side");
    await openConnect(env, await run.connectUrl());
    await env.d.click(await env.d.find("#deny"));
    const started = Date.now();
    const code = await run.exit(20_000);
    assert(code !== 0, "cs test failed");
    assert(run.output.includes("you denied the test run in Chrome"), "says denied:\n" + run.output);
    assert(Date.now() - started < 10_000, "fails at once, not on the timeout");
    log("deny ->", run.output.trim().split("\n").pop());
  },

  async timeout(env) {
    const started = Date.now();
    const run = startCs(env, "external.side", { timeoutSecs: 3 });
    await run.connectUrl(); // nobody opens it
    const code = await run.exit(20_000);
    assert(code !== 0, "cs test failed");
    assert(run.output.includes("Chrome didn't connect within 3 s"), "timeout message:\n" + run.output);
    assert(run.output.includes("Load unpacked") && run.output.includes("apps/browser-extension"), "install steps:\n" + run.output);
    assert(Date.now() - started < 15_000, "took the configured timeout");
    log("timeout ->", run.output.trim().split("\n").pop().slice(0, 120) + "…");
  },

  async tab_closed(env) {
    const run = startCs(env, "external-slow.side");
    await openConnect(env, await run.connectUrl());
    await allow(env, "new");
    await fixtureTab(env); // `open` has run; the test is in its 8 s pause
    await sleep(1000);
    const started = Date.now();
    await env.d.closeWindow();
    await env.d.switchTo((await env.d.handles())[0]);
    const code = await run.exit(30_000);
    assert(code !== 0, "cs test failed");
    assert(run.output.includes("Chrome ended the test run: tab closed"), "says the tab closed:\n" + run.output);
    assert(!/click id=save/.test(run.output.split("tab closed")[1] ?? ""), "no step after the failure ran");
    assert(Date.now() - started < 5_000, "stopped at once, not after the 8 s pause");
    log("tab closed ->", (run.output.match(/.*FAILED: Chrome ended.*/) || [""])[0].trim().slice(0, 160));
  },

  async unsupported(env) {
    const run = startCs(env, "external-unsupported.side");
    await openConnect(env, await run.connectUrl());
    await allow(env, "new");
    const code = await run.exit();
    assert(code !== 0, "cs test failed");
    assert(run.output.includes("isn't supported on --target external"), "clear unsupported error:\n" + run.output);
    log("unsupported ->", (run.output.match(/.*isn't supported.*/) || [""])[0].trim());
  },
};

// ------------------------------------------------------------------- main

const wanted = process.argv.slice(2);
const names = wanted.length ? wanted : Object.keys(cases);
let failed = 0;
for (const name of names) {
  if (!cases[name]) { console.error(`unknown case ${name}`); process.exit(2); }
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "cs-ext-e2e-"));
  const home = path.join(tmp, "home");
  fs.mkdirSync(home);
  const t0 = Date.now();
  let chrome, driver, d, fixtures;
  try {
    console.log(`== ${name}`);
    chrome = await launchChrome({ extensionDir: EXT_DIR, headless: !process.env.CS_HEADED });
    driver = await startChromedriver(CHROMEDRIVER);
    d = await WebDriver.attach(driver.url, chrome.debuggerAddress);
    fixtures = await serveFixtures();
    await cases[name]({ chrome, d, fixtures, home, tmp });
    console.log(`   ok (${((Date.now() - t0) / 1000).toFixed(1)} s)`);
  } catch (e) {
    failed++;
    console.log(`   FAIL: ${e.stack || e}`);
  } finally {
    await d?.quit();
    driver?.kill();
    await chrome?.close();
    fixtures?.close();
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
console.log(failed ? `${failed} of ${names.length} failed` : `all ${names.length} passed`);
process.exit(failed ? 1 : 0);
