// Side-file test for apps/browser-mcp/server.mjs.
// Run: node --test apps/browser-mcp/server.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { GUIDE, PERSON_ENDED, TOOLS } from "./server.mjs";
import { TOOLS as POPUP_TOOLS } from "../browser-extension/tools.js";

test("apps/browser-mcp/server.mjs exposes the full v0.6.0 tool list", () => {
  assert.deepEqual(TOOLS.map((t) => t.name), POPUP_TOOLS.map((t) => t[0]));
  const start = TOOLS.find((t) => t.name === "browser_start");
  assert.ok(start.inputSchema.properties.urlContains, "browser_start supports urlContains");
  assert.ok(start.inputSchema.properties.tab, "browser_start supports tab");
});

test("agents get the guide on connect and from browser_help", async () => {
  const p = spawn(process.execPath, [fileURLToPath(new URL("./server.mjs", import.meta.url))], { stdio: ["pipe", "pipe", "ignore"] });
  let out = "";
  p.stdout.on("data", (d) => { out += d; });
  const done = new Promise((r) => p.on("close", r));
  p.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} }) + "\n");
  p.stdin.end(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "browser_help" } }) + "\n");
  await done;
  const by = Object.fromEntries(out.trim().split("\n").map((l) => JSON.parse(l)).map((m) => [m.id, m.result]));
  assert.equal(by[1].instructions, GUIDE);
  assert.equal(by[2].content[0].text, GUIDE);
});

test("the guide names only tools that exist", () => {
  const names = TOOLS.map((t) => t.name);
  for (const [n] of GUIDE.matchAll(/browser_[a-z_]+/g)) assert.ok(names.includes(n), `${n} is a tool`);
});

test("every way the person can end a session is known", async () => {
  const { readFileSync } = await import("node:fs");
  const bg = readFileSync(new URL("../browser-extension/background.js", import.meta.url), "utf8");
  for (const why of ["stopped_by_user", "tab_closed", "removed", "disabled"]) assert.ok(bg.includes(`endRun("${why}")`) && PERSON_ENDED[why], why);
  assert.ok(PERSON_ENDED.canceled_by_user);
});
