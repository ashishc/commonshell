// Launch a throwaway Chrome with the extension loaded unpacked, and a tiny
// WebDriver client for chromedriver.
//
// Branded Chrome 137+ ignores --load-extension, so this starts Chrome with
// --remote-debugging-pipe --enable-unsafe-extension-debugging and calls the
// CDP method Extensions.loadUnpacked over the pipe. Chrome also gets
// --remote-debugging-port=0 (loopback only) so chromedriver can attach to the
// same browser with goog:chromeOptions.debuggerAddress.
//
// Always uses a new temporary --user-data-dir; never a real profile.

import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";

// Fixed by the `key` in manifest.json (see PROTOCOL.md).
export const EXTENSION_ID = "fgififcapjiaemdealhicdjabofplffh";

export const CHROME = process.env.CS_CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

export async function launchChrome({ extensionDir, headless = true, env = process.env, nativeHost }) {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "cs-ext-test-"));
  // The Commonshell helper ("Over SSH" → Connect), registered with this profile only.
  if (nativeHost) {
    const r = spawnSync(nativeHost, ["browser-link", "install"], { env: { ...process.env, COMMONSHELL_CHROME_NMH_DIR: path.join(profile, "NativeMessagingHosts") }, encoding: "utf8" });
    if (r.status !== 0) throw new Error(`cs browser-link install: ${r.stderr || r.stdout}`);
  }
  const args = [
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-search-engine-choice-screen",
    "--remote-debugging-pipe",
    "--remote-debugging-port=0",
    "--remote-debugging-address=127.0.0.1",
    "--enable-unsafe-extension-debugging",
    "--window-size=1100,800",
    ...(headless ? ["--headless=new"] : []),
    "about:blank",
  ];
  const proc = spawn(CHROME, args, { env, stdio: ["ignore", "ignore", "pipe", "pipe", "pipe"] });
  let stderr = "";
  proc.stderr.on("data", (d) => { stderr += d; if (stderr.length > 20000) stderr = stderr.slice(-10000); });

  // CDP over the pipe: fd 3 is Chrome's input, fd 4 its output, \0-separated JSON.
  const toChrome = proc.stdio[3], fromChrome = proc.stdio[4];
  let pend = "", nextId = 1;
  const waiting = new Map();
  fromChrome.on("data", (d) => {
    pend += d.toString("utf8");
    let i;
    while ((i = pend.indexOf("\0")) >= 0) {
      const msg = JSON.parse(pend.slice(0, i));
      pend = pend.slice(i + 1);
      if (msg.id && waiting.has(msg.id)) { waiting.get(msg.id)(msg); waiting.delete(msg.id); }
    }
  });
  const pipeCdp = (method, params = {}) => new Promise((resolve, reject) => {
    const id = nextId++;
    waiting.set(id, (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)));
    toChrome.write(JSON.stringify({ id, method, params }) + "\0");
  });

  let extId, debugPort;
  try {
    ({ id: extId } = await Promise.race([
      pipeCdp("Extensions.loadUnpacked", { path: extensionDir }),
      sleep(15_000).then(() => { throw new Error("Extensions.loadUnpacked timed out\n" + stderr); }),
    ]));
    // The manifest's `key` pins the ID, so the runner can know it in advance.
    // The store package has no key, so its ID differs.
    if (JSON.parse(fs.readFileSync(path.join(extensionDir, "manifest.json"), "utf8")).key && extId !== EXTENSION_ID) throw new Error(`extension loaded as ${extId}, expected ${EXTENSION_ID}`);
    // DevToolsActivePort holds the port chosen for --remote-debugging-port=0.
    const portFile = path.join(profile, "DevToolsActivePort");
    const deadline = Date.now() + 10_000;
    while (!fs.existsSync(portFile)) {
      if (Date.now() > deadline) throw new Error("Chrome did not write DevToolsActivePort\n" + stderr);
      await sleep(100);
    }
    debugPort = Number(fs.readFileSync(portFile, "utf8").split("\n")[0]);
  } catch (e) {
    proc.kill("SIGKILL");
    fs.rmSync(profile, { recursive: true, force: true });
    throw e;
  }

  return {
    extId,
    debuggerAddress: `127.0.0.1:${debugPort}`,
    profile,
    pipeCdp,
    async close() {
      try { await Promise.race([pipeCdp("Browser.close"), sleep(3000)]); } catch {}
      if (proc.exitCode == null) proc.kill("SIGKILL");
      await sleep(300);
      fs.rmSync(profile, { recursive: true, force: true });
    },
  };
}

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.once("error", reject);
    srv.listen(0, "127.0.0.1", () => { const { port } = srv.address(); srv.close(() => resolve(port)); });
  });
}

export function sleep(ms) { return new Promise((r) => setTimeout(r, ms)); }

// -------------------------------------------------------------- WebDriver

export async function startChromedriver(binary) {
  const port = await freePort();
  // chromedriver binds loopback by default; --allowed-ips keeps it local-only.
  const proc = spawn(binary, [`--port=${port}`, "--allowed-ips=127.0.0.1"], { stdio: "ignore" });
  const url = `http://127.0.0.1:${port}`;
  const deadline = Date.now() + 10_000;
  for (;;) {
    try { if ((await (await fetch(url + "/status")).json()).value?.ready) break; } catch {}
    if (Date.now() > deadline) { proc.kill(); throw new Error("chromedriver did not start"); }
    await sleep(100);
  }
  return { url, kill: () => proc.kill() };
}

export class WebDriver {
  static async attach(driverUrl, debuggerAddress) {
    const res = await wd(driverUrl, "POST", "/session", {
      capabilities: { alwaysMatch: { browserName: "chrome", "goog:chromeOptions": { debuggerAddress } } },
    });
    return new WebDriver(driverUrl, res.sessionId);
  }
  constructor(url, id) { this.base = `${url}/session/${id}`; this.url = url; }
  cmd(method, p, body) { return wd(this.base, method, p, body); }
  navigate(url) { return this.cmd("POST", "/url", { url }); }
  currentUrl() { return this.cmd("GET", "/url"); }
  handles() { return this.cmd("GET", "/window/handles"); }
  switchTo(handle) { return this.cmd("POST", "/window", { handle }); }
  newTab() { return this.cmd("POST", "/window/new", { type: "tab" }); }
  closeWindow() { return this.cmd("DELETE", "/window"); }
  exec(script, args = []) { return this.cmd("POST", "/execute/sync", { script, args }); }
  execAsync(script, args = []) { return this.cmd("POST", "/execute/async", { script, args }); }
  async find(css) { const r = await this.cmd("POST", "/element", { using: "css selector", value: css }); return Object.values(r)[0]; }
  click(el) { return this.cmd("POST", `/element/${el}/click`, {}); }
  type(el, text) { return this.cmd("POST", `/element/${el}/value`, { text }); }
  async waitFor(fn, ms = 10_000, what = "condition") {
    const deadline = Date.now() + ms;
    let last;
    for (;;) {
      try { const v = await fn(); if (v) return v; } catch (e) { last = e; }
      if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}${last ? ": " + last.message : ""}`);
      await sleep(150);
    }
  }
  // Switch to the window whose URL satisfies pred.
  async switchToUrl(pred, ms = 10_000) {
    return this.waitFor(async () => {
      for (const h of await this.handles()) {
        try { await this.switchTo(h); if (pred(await this.currentUrl())) return h; } catch {}
      }
      return null;
    }, ms, "window");
  }
  async quit() { try { await wd(this.base, "DELETE", ""); } catch {} }
}

async function wd(base, method, p, body) {
  const res = await fetch(base + p, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const json = await res.json();
  if (!res.ok || json.value?.error) throw new Error(`WebDriver ${method} ${p}: ${json.value?.error} ${json.value?.message?.split("\n")[0] ?? ""}`);
  return json.value;
}
