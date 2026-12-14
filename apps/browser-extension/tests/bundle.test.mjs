// The popup's one-file download: built from the extension's files, it runs
// on its own (library, JSON lines, MCP server). No browser needed.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { buildBundle } from "../bundle.js";

const EXT = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const ROOT = path.join(EXT, "../..");

test("client/ is the MCP server's current code", () => {
  const same = (a, b) => assert.equal(fs.readFileSync(path.join(EXT, "client", a), "utf8"), fs.readFileSync(path.join(ROOT, b), "utf8"), `client/${a} differs from ${b}`);
  same("server.mjs", "apps/browser-mcp/server.mjs");
  same("movie.mjs", "apps/browser-mcp/movie.mjs");
});

function run(file, args, input) {
  return new Promise((resolve, reject) => {
    const p = spawn(process.execPath, [file, ...args], { stdio: ["pipe", "pipe", "pipe"], env: { ...process.env, XDG_CACHE_HOME: path.dirname(file) } });
    let out = "", err = "";
    p.stdout.on("data", (b) => { out += b; });
    p.stderr.on("data", (b) => { err += b; });
    p.on("error", reject);
    p.on("close", () => resolve({ out, err }));
    p.stdin.end(input);
  });
}

test("the download runs on its own", async () => {
  const text = await buildBundle(async (p) => new Uint8Array(fs.readFileSync(path.join(EXT, p))), "test");
  assert.ok(text.length < 2_000_000, `about 1.5 MB, not ${text.length}`);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "csb-bundle-"));
  try {
    const file = path.join(dir, "commonshell-browser.mjs");
    fs.writeFileSync(file, text);
    // JSON lines
    const lines = await run(file, [], JSON.stringify({ id: 1, method: "connect", params: { code: "x" } }) + "\n");
    assert.match(JSON.parse(lines.out).error, /csb1\./, lines.err);
    // the MCP server
    const m = await run(file, ["--mcp"], JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }) + "\n");
    const tools = JSON.parse(m.out.split("\n")[0]).result.tools.map((t) => t.name);
    assert.ok(tools.includes("browser_navigate"), m.out + m.err);
    // the library
    process.env.XDG_CACHE_HOME = dir;
    const lib = await import(pathToFileURL(file).href);
    assert.equal(typeof lib.mcp, "function");
    await assert.rejects(lib.connect("nope"), /csb1\./);
    assert.ok(fs.existsSync(path.join(dir, "commonshell-browser")), "unpacked into the cache");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
