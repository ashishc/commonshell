#!/usr/bin/env node
// commonshell-browser: use a Chrome that runs the Commonshell Browser Link
// extension from your own code, over an end-to-end encrypted peer-to-peer
// link (iroh, as the cs-web wasm in pkg/). Apache-2.0.
//
// As a JavaScript module:
//
//   import { connect } from "commonshell-browser";
//   const browser = await connect("csb1.…");        // the code from the popup
//   const tab = await browser.start("My script");   // a new tab there
//   await tab.navigate("https://example.com/");
//   console.log(await tab.evaluate("document.title"));
//   await tab.stop();
//   browser.close();
//
// Or with the MCP tools an agent gets (list them, then call them):
//
//   import { mcp } from "commonshell-browser";
//   const b = await mcp("csb1.…");
//   console.log(await b.tools());                  // names, descriptions, schemas
//   await b.call("browser_start", { name: "My script" });
//   await b.call("browser_navigate", { url: "https://example.com/" });
//   console.log(await b.call("browser_snapshot"));
//   await b.call("browser_stop");
//   b.close();
//
// As a process (what the Python package uses): `commonshell-browser` reads one
// JSON request per line on stdin, {"id", "method", "params"}, and writes
// {"id", "result"} or {"id", "error"} per line on stdout. Methods: connect
// {code, name?}, start {name?, tab?}, navigate {url}, evaluate {expression},
// cdp {method, params?}, screenshot {} (base64 PNG), info {}, stop {}.

import { spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const CALL_MS = 60_000;

let wasm = null;
async function loadWasm() {
  if (wasm) return wasm;
  const dir = [path.join(HERE, "pkg"), path.join(HERE, "../pkg"), path.join(HERE, "../../chrome/pkg")].find((d) => fs.existsSync(path.join(d, "cs_web_bg.wasm")));
  if (!dir) throw new Error("the link (pkg/cs_web_bg.wasm) is missing from this package");
  const m = await import(path.join(dir, "cs_web.js"));
  await m.default({ module_or_path: fs.readFileSync(path.join(dir, "cs_web_bg.wasm")) });
  return (wasm = m);
}

// http://127.0.0.1:<port>/<secret>, answering its secret: the extension
// fetches it to show this client as on "This computer". Loopback only.
let here = null;
function hereUrl() {
  here ??= new Promise((resolve) => {
    const secret = crypto.randomBytes(24).toString("base64url");
    const srv = http.createServer((req, res) => {
      const ok = req.method === "GET" && req.url === `/${secret}`;
      res.writeHead(ok ? 200 : 404, { "access-control-allow-origin": "*", "content-type": "text/plain", "cache-control": "no-store" });
      res.end(ok ? secret : "");
    });
    srv.on("error", () => resolve(undefined));
    srv.listen(0, "127.0.0.1", () => { srv.unref(); resolve(`http://127.0.0.1:${srv.address().port}/${secret}`); });
  });
  return here;
}

// This computer's network addresses, for the browser's popup (whoami).
function localIps() {
  const all = Object.values(os.networkInterfaces()).flat().filter((a) => a && !a.internal && !/^fe80:/i.test(a.address));
  return [...all.filter((a) => a.family === "IPv4"), ...all.filter((a) => a.family !== "IPv4")].map((a) => a.address).slice(0, 4);
}

/** Dial the browser showing `code` (csb1.…). `name` is shown in its popup. */
export async function connect(code = process.env.COMMONSHELL_BROWSER_CODE, { name = "Script" } = {}) {
  code = String(code ?? "").trim();
  if (!code.startsWith("csb1.")) throw new Error("give the connection code from the Browser Link popup (it starts with csb1.)");
  const m = await loadWasm();
  const device = await m.CsDevice.start(undefined, m.CsDevice.relay_of(code) ?? undefined);
  const [session, browserName] = await device.dial(code, String(name).slice(0, 80), 30_000);
  await session.call("whoami", JSON.stringify({ machine: os.hostname().slice(0, 80), here: await hereUrl(), ips: localIps() }), 5000).catch(() => {});
  const call = async (what, args, ms = CALL_MS) => JSON.parse(await session.call(what, JSON.stringify(args), ms));
  return {
    name: browserName,
    /** Start a session: a new tab, the active one ({tab: "active"}) or the open tab whose URL has urlContains. */
    async start(runName = "Script", { tab, urlContains } = {}) {
      const nonce = crypto.randomBytes(32).toString("base64url");
      const hello = await call("test_start", { run: String(runName).slice(0, 200), nonce, from: String(name).slice(0, 80), ...(tab === "active" ? { tab } : {}), ...(urlContains ? { url_contains: String(urlContains) } : {}) });
      if (hello.type !== "hello" || hello.nonce !== nonce) throw new Error(`the browser didn't start the session (${hello.why ?? hello.type})`);
      const act = (action, args = {}, ms) => call("test_call", { nonce, action, args }, ms);
      const cdp = (method, params = {}) => act("cdp", { method, params });
      return {
        tab: hello.tab,
        /** Until the tab has loaded a page (after a click or location.reload()): {url, title, status, timedOut}. */
        waitLoad: ({ before = null, timeout = 60 } = {}) => act("wait_load", { before, ms: Math.min(Math.max(timeout, 1), 180) * 1000 }, Math.min(Math.max(timeout, 1), 180) * 1000 + 10_000),
        cdp,
        /** Go to url and wait until the tab has loaded it (redirects included): {url, title}. */
        async navigate(url, { timeout = 60 } = {}) {
          const before = (await act("info")).url;
          await act("navigate", { url: String(url) });
          const ms = Math.min(Math.max(timeout, 1), 180) * 1000;
          const s = await act("wait_load", { before: before === String(url) ? null : before, ms }, ms + 10_000).catch((e) => {
            if (/unknown action/.test(String(e?.message))) return null; // an older extension
            throw e;
          });
          if (s?.timedOut) throw new Error(`${url} was still loading after ${timeout} s: the tab is at ${s.url || "?"} (${s.status})`);
          return s ? { url: s.url, title: s.title } : { url: String(url) };
        },
        async evaluate(expression) {
          const res = await cdp("Runtime.evaluate", { expression: String(expression), returnByValue: true, awaitPromise: true });
          if (res.exceptionDetails) throw new Error(res.exceptionDetails.exception?.description ?? res.exceptionDetails.text ?? "script error");
          return res.result?.value;
        },
        screenshot: async () => (await act("screenshot")).data,
        info: () => act("info"),
        stop: () => act("detach"),
      };
    },
    close() { session.close(); device.close?.(); },
  };
}

// ------------------------------------------------- the MCP tool API

/**
 * The browser's MCP tools from a script: the same tools an agent gets from
 * commonshell-browser-mcp (browser_start, browser_navigate, browser_snapshot,
 * browser_click, …). `tools()` lists them with their input schemas; `call(name,
 * args)` performs one and returns its text (parsed as JSON when it is JSON) or,
 * for a screenshot, {image: base64 PNG}. Runs the MCP server as a child process.
 */
export async function mcp(code = process.env.COMMONSHELL_BROWSER_CODE, { name = "Script", server = process.env.COMMONSHELL_BROWSER_MCP } = {}) {
  code = String(code ?? "").trim();
  if (!code.startsWith("csb1.")) throw new Error("give the connection code from the Browser Link popup (it starts with csb1.)");
  // Next to this file (the one-file download), or in a source checkout.
  server ??= [path.join(HERE, "server.mjs"), path.join(HERE, "../../mcp/server.mjs")].find((p) => fs.existsSync(p)) ?? null;
  const [cmd, args] = server ? [process.execPath, [server]] : ["npx", ["-y", "commonshell-browser-mcp"]];
  const proc = spawn(cmd, args, { env: { ...process.env, COMMONSHELL_BROWSER_CODE: code }, stdio: ["pipe", "pipe", "pipe"] });
  const waiting = new Map();
  let n = 0, buf = "", err = "";
  const fail = (e) => { for (const w of waiting.values()) w.reject(e); waiting.clear(); };
  proc.stdout.on("data", (d) => {
    buf += d;
    for (let i; (i = buf.indexOf("\n")) >= 0;) {
      const line = buf.slice(0, i); buf = buf.slice(i + 1);
      let j; try { j = JSON.parse(line); } catch { continue; }
      const w = waiting.get(j.id); if (!w) continue;
      waiting.delete(j.id);
      j.error ? w.reject(new Error(j.error.message ?? JSON.stringify(j.error))) : w.resolve(j.result);
    }
  });
  proc.stderr.on("data", (d) => { err = (err + d).slice(-2000); });
  proc.on("error", fail);
  proc.on("exit", (c) => fail(new Error(`the MCP server stopped (${c})${err ? `: ${err.trim()}` : ""}`)));
  const send = (method, params) => new Promise((resolve, reject) => {
    const id = ++n;
    waiting.set(id, { resolve, reject });
    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
  await send("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: String(name).slice(0, 80), version: "1" } });
  proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
  return {
    /** [{name, description, inputSchema}] */
    tools: async () => (await send("tools/list", {})).tools,
    async call(tool, args = {}) {
      const r = await send("tools/call", { name: tool, arguments: args });
      const texts = (r.content ?? []).filter((c) => c.type === "text").map((c) => c.text).join("\n");
      if (r.isError) throw new Error(texts || `${tool} failed`);
      const image = r.content?.find((c) => c.type === "image");
      if (image) return { image: image.data, text: texts };
      try { return JSON.parse(texts); } catch { return texts; }
    },
    close() { proc.stdin.end(); setTimeout(() => proc.kill(), 2000).unref(); },
  };
}

// ------------------------------------------------- JSON lines (Python)

/** Serves the JSON-lines protocol on stdin/stdout (what the Python package uses). */
export async function serveLines() {
  let browser = null, tab = null;
  const need = (x, what) => { if (!x) throw new Error(`call ${what} first`); return x; };
  const methods = {
    connect: async (p) => { browser?.close(); tab = null; browser = await connect(p.code, { name: p.name ?? "Python script" }); return { browser: browser.name }; },
    start: async (p) => { tab = await need(browser, "connect").start(p.name, { tab: p.tab, urlContains: p.url_contains }); return { tab: tab.tab }; },
    navigate: (p) => need(tab, "start").navigate(p.url),
    evaluate: (p) => need(tab, "start").evaluate(p.expression),
    cdp: (p) => need(tab, "start").cdp(p.method, p.params ?? {}),
    screenshot: () => need(tab, "start").screenshot(),
    info: () => need(tab, "start").info(),
    stop: async () => { const r = await need(tab, "start").stop(); tab = null; return r; },
  };
  const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
  for await (const line of readline.createInterface({ input: process.stdin })) {
    if (!line.trim()) continue;
    let req;
    try { req = JSON.parse(line); } catch { out({ id: null, error: "not JSON" }); continue; }
    const f = methods[req.method];
    try {
      if (!f) throw new Error(`unknown method: ${req.method}`);
      out({ id: req.id, result: (await f(req.params ?? {})) ?? null });
    } catch (e) {
      out({ id: req.id, error: String(e?.message ?? e) });
    }
  }
  browser?.close();
  process.exit(0);
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) serveLines();
