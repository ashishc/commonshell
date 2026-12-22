// Run: node --test apps/unreal-mcp/kit/scripts/blender-mcp.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("blender-mcp.sh", import.meta.url));
const run = (arg, env = {}) => spawnSync("sh", [script, ...arg], { encoding: "utf8", env: { ...process.env, ...env } });

test("the bridge listens on localhost only, with its own profile", () => {
  const r = run(["bridge"], { DRY_RUN: "1", GAMEDEV_HOME: "/tmp/g", BLENDER_MCP_PORT: "9999" });
  assert.equal(r.status, 0);
  assert.match(r.stdout, /^\/tmp\/g\/blender-profile blender .*--host localhost --port 9999$/m);
});

test("no command: says how to use it", () => {
  const r = run([]);
  assert.equal(r.status, 2);
  assert.match(r.stderr, /usage/);
});
