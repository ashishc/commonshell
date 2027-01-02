// Offline checks: no browser needed. The live test is the `client` case of
// scripts/test-remote.sh.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { connect } from "./index.mjs";

const LIB = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");

test("connect refuses what isn't a connection code", async () => {
  await assert.rejects(connect("hello"), /csb1\./);
  await assert.rejects(connect(""), /csb1\./);
});

function lines(input) {
  return new Promise((resolve, reject) => {
    const p = spawn(process.execPath, [path.join(LIB, "js/index.mjs")], { stdio: ["pipe", "pipe", "inherit"] });
    let out = "";
    p.stdout.on("data", (b) => { out += b; });
    p.on("error", reject);
    p.on("close", () => resolve(out.trim().split("\n").map((l) => JSON.parse(l))));
    p.stdin.end(input.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join("\n") + "\n");
  });
}

test("the process answers each JSON line, errors included", async () => {
  const r = await lines([{ id: 1, method: "navigate", params: { url: "https://example.com/" } }, { id: 2, method: "nope" }, "not json", { id: 3, method: "connect", params: { code: "x" } }]);
  assert.deepEqual(r.map((x) => x.id), [1, 2, null, 3]);
  assert.match(r[0].error, /call start first/);
  assert.match(r[1].error, /unknown method/);
  assert.equal(r[2].error, "not JSON");
  assert.match(r[3].error, /csb1\./);
});

test("the extension's copy of the client is this one (scripts/build.sh refreshes it)", () => {
  const read = (p) => fs.readFileSync(path.join(LIB, p), "utf8");
  assert.equal(read("js/index.mjs"), read("../browser-extension/client/index.mjs"));
});
