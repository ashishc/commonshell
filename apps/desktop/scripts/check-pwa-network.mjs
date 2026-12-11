// Checks that the built phone web app (dist-pwa, the page that holds the phone's
// private key) runs no script from another site, and contacts no analytics unless the
// person turned usage counts on. Run after `npm run pwa:build`; needs Chrome (CS_CHROME).
//
// Chrome opens the real build as http://app.commonshell.com, served from this machine
// with the headers in _headers. Every other name fails to resolve, so nothing leaves
// the machine, but each request the page tries is still seen.
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync, existsSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const dist = fileURLToPath(new URL("../dist-pwa/", import.meta.url));
export function findChrome(env = process.env, platform = process.platform, hasFile = existsSync) {
  if (env.CS_CHROME) return env.CS_CHROME;
  const candidates =
    platform === "win32"
      ? [
          env.PROGRAMFILES && join(env.PROGRAMFILES, "Google", "Chrome", "Application", "chrome.exe"),
          "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
          env["PROGRAMFILES(X86)"] && join(env["PROGRAMFILES(X86)"], "Google", "Chrome", "Application", "chrome.exe"),
          "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
          env.LOCALAPPDATA && join(env.LOCALAPPDATA, "Google", "Chrome", "Application", "chrome.exe"),
        ]
      : platform === "darwin"
        ? ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
        : ["/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser"];
  return candidates.find((p) => p && hasFile(p)) ?? candidates.find(Boolean);
}

export function parseRootHeaders(raw) {
  const text = raw.replace(/\r\n/g, "\n");
  const hasNoTransform = /^\/\n  Cache-Control: public, .*no-transform$/m.test(text);
  const headers = {};
  let at = "";
  for (const line of text.split("\n")) {
    if (/^\S/.test(line)) at = line.trim();
    else if (line.trim() && at === "/*") headers[line.slice(0, line.indexOf(":")).trim()] = line.slice(line.indexOf(":") + 1).trim();
  }
  return { hasNoTransform, headers };
}

const SITE = "http://app.commonshell.com";
const COLLECTOR = "https://app.analite.dev/collect/batch";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function check(ok, what, detail = "") {
  if (!ok) throw new Error(`${what} ${detail}`);
  console.log(`ok: ${what}`);
}

async function main() {
const CHROME = findChrome();

// 1. The files.
const page = readFileSync(join(dist, "index.html"), "utf8");
const tags = [...page.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)];
check(tags.length > 0, "the page has its scripts");
for (const [tag, attrs, inline] of tags) {
  const src = /\bsrc="([^"]*)"/.exec(attrs)?.[1];
  check(src?.startsWith("/") && !src.startsWith("//") && inline.trim() === "", `own script file ${src}`, tag.slice(0, 200));
}
for (const f of ["index.html", "sw.js", "theme.js", ...readdirSync(join(dist, "assets")).map((a) => `assets/${a}`)]) {
  if (!/\.(js|html)$/.test(f)) continue;
  if (/tracker\.js|analite-script|importScripts\(/.test(readFileSync(join(dist, f), "utf8"))) throw new Error(`${f} loads a remote script`);
}
console.log("ok: no built file names a tracker script");
const policy = /content="([^"]*)"\s*\/?>/.exec(page.slice(page.indexOf("Content-Security-Policy")))?.[1] ?? "";
check(/script-src 'self' 'wasm-unsafe-eval';/.test(policy), "the page's policy allows only its own scripts", policy);

// 2. The page in Chrome.
// Without no-transform, Cloudflare adds its own analytics script to the page as it passes.
const { hasNoTransform, headers } = parseRootHeaders(readFileSync(join(dist, "_headers"), "utf8"));
check(hasNoTransform, "nobody on the way may add to the page");
check(headers["Content-Security-Policy"]?.startsWith(policy), "the same policy is sent as a header");
const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html", ".wasm": "application/wasm", ".json": "application/json", ".png": "image/png" };
const server = createServer((req, res) => {
  const path = new URL(req.url, SITE).pathname;
  const file = join(dist, path === "/" ? "index.html" : path);
  if (!file.startsWith(dist) || !existsSync(file)) return res.writeHead(404).end();
  res.writeHead(200, { ...headers, "content-type": types[extname(file)] ?? "application/octet-stream" }).end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const profile = mkdtempSync(join(tmpdir(), "cs-pwa-net-"));
const chrome = spawn(
  CHROME,
  // Treated as https, like the real site: crypto.subtle and service workers need that.
  ["--headless=new", `--unsafely-treat-insecure-origin-as-secure=${SITE}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--remote-debugging-port=0",
    `--host-resolver-rules=MAP app.commonshell.com 127.0.0.1:${server.address().port}, MAP * ~NOTFOUND, EXCLUDE 127.0.0.1`, "about:blank"],
  { stdio: "ignore" },
);
try {
  const portFile = join(profile, "DevToolsActivePort");
  for (let i = 0; !existsSync(portFile) && i < 100; i++) await sleep(100);
  const port = readFileSync(portFile, "utf8").split(/\r?\n/)[0].trim();
  const target = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page");
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r, e) => ((ws.onopen = r), (ws.onerror = e)));
  let next = 1;
  const waiting = new Map();
  const errors = [];
  const asked = []; // every request the page tried
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) waiting.get(m.id)?.(m);
    else if (m.method === "Runtime.exceptionThrown") errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
    else if (m.method === "Network.requestWillBeSent") asked.push({ url: m.params.request.url, type: m.params.type, body: m.params.request.postData });
  };
  const cdp = (method, params = {}) => new Promise((r) => { waiting.set(next, r); ws.send(JSON.stringify({ id: next++, method, params })); });
  const run = async (expression) => {
    const { result } = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? expression);
    return result.result.value;
  };
  await cdp("Network.enable");
  await cdp("Page.enable");
  await cdp("Runtime.enable");
  // Every script or request the policy refuses, kept from the first line of the page.
  await cdp("Page.addScriptToEvaluateOnNewDocument", {
    source: "window.refused=[];document.addEventListener('securitypolicyviolation',(e)=>refused.push(e.effectiveDirective+' '+e.blockedURI))",
  });
  const outside = () => asked.filter((r) => !r.url.startsWith(`${SITE}/`) && !/^(data|blob):/.test(r.url));
  const open = async () => {
    asked.length = 0;
    await cdp("Page.navigate", { url: `${SITE}/` });
    await sleep(8000); // longer than the 5 s before counts are sent
    const text = await run("document.body.innerText");
    check(text.includes("Pair with your Mac"), "the pairing screen is shown", JSON.stringify([text.slice(0, 200), await run("refused"), errors]));
    const refused = await run("refused");
    check(refused.length === 0, "the policy breaks nothing the page needs", JSON.stringify(refused));
  };

  await open();
  check(asked.length > 3 && outside().length === 0, `usage counts off: all ${asked.length} requests went to the page's own site`, JSON.stringify(outside()));
  check((await run("localStorage.getItem('cs.usage.id')")) === null, "usage counts off: no ID is made");
  check(await run("WebAssembly.instantiate(new Uint8Array([0,97,115,109,1,0,0,0])).then(()=>true)"), "WebAssembly still runs (the encrypted link needs it)");
  await run("new Promise((r)=>{const s=document.createElement('script');s.src='https://app.analite.dev/tracker.js';s.onload=()=>r();s.onerror=()=>r();document.head.append(s)})");
  check((await run("refused")).some((r) => r.startsWith("script-src-elem https://app.analite.dev")), "a script from another site is refused by the policy");

  await run("localStorage.setItem('cs.usage.on','yes')");
  await open();
  const sent = outside();
  check(sent.length > 0 && sent.every((r) => r.url === COLLECTOR && r.type !== "Script"), "usage counts on: only the collector is contacted, and not for a script", JSON.stringify(sent));
  console.log("pwa network: all passed");
} finally {
  if (process.platform === "win32" && chrome.pid) {
    try {
      execFileSync("taskkill", ["/F", "/T", "/PID", String(chrome.pid)], { stdio: "ignore" });
    } catch {}
  } else {
    chrome.kill();
  }
  server.close();
  await sleep(500);
  rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
