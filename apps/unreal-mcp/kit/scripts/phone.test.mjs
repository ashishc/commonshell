// Run: node --test apps/unreal-mcp/kit/scripts/phone.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("phone.sh", import.meta.url));

// A folder with a stand-in adb (knows only "emu-1"), appium and cs.
function tools(t) {
  const dir = mkdtempSync(join(tmpdir(), "phone-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = (name, text) => { writeFileSync(join(dir, name), text); chmodSync(join(dir, name), 0o755); };
  bin("adb", `#!/bin/sh\n[ "$2" = emu-1 ] && echo device\n`);
  bin("appium", `#!${process.execPath}\nconst a=process.argv.slice(2);require("fs").writeFileSync(${JSON.stringify(join(dir, "appium.txt"))},a.join(" "));require("http").createServer((q,s)=>s.end("{}")).listen(Number(a[a.indexOf("--port")+1]),"127.0.0.1");\n`);
  bin("cs", `#!/bin/sh\necho "cs $*"\nexit \${CS_EXIT:-0}\n`);
  return { dir, env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, ADB: join(dir, "adb"), CS: join(dir, "cs") } };
}
const freePort = () => new Promise((done) => { const s = createServer().listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => done(port)); }); });

test("asks for the phone, and refuses one that isn't there", (t) => {
  const { env } = tools(t);
  assert.equal(spawnSync("sh", [script, "app", "x.side"], { env }).status, 2);
  const r = spawnSync("sh", [script, "other", "app", "x.side"], { env, encoding: "utf8" });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /no ready device "other"/);
});

test("locks its Appium to that phone, passes on the result and stops Appium", async (t) => {
  const { dir, env } = tools(t);
  const port = await freePort();
  const r = spawnSync("sh", [script, "emu-1", "com.x", "x.side"], { env: { ...env, APPIUM_PORT: port, CS_EXIT: "1" }, encoding: "utf8" });
  assert.equal(r.status, 1);
  assert.match(readFileSync(join(dir, "appium.txt"), "utf8"), /--address 127\.0\.0\.1 .*"appium:udid":"emu-1"/);
  assert.match(r.stdout, new RegExp(`cs test --side x.side --target android --appium http://127.0.0.1:${port} --app com.x`));
  await assert.rejects(fetch(`http://127.0.0.1:${port}/status`));
});

test("won't use an Appium that is already running", async (t) => {
  const { env } = tools(t);
  const s = createServer((q, a) => a.end("{}"));
  await new Promise((done) => s.listen(0, "127.0.0.1", done));
  t.after(() => s.close());
  const p = spawn("sh", [script, "emu-1", "com.x", "x.side"], { env: { ...env, APPIUM_PORT: s.address().port } });
  let err = ""; p.stderr.on("data", (d) => { err += d; });
  assert.equal(await new Promise((done) => p.on("close", done)), 1);
  assert.match(err, /already has an Appium/);
});
