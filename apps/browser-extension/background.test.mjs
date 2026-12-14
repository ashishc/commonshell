// Side-file test for background.js: verifies opt-in usage privacy default,
// v0.6.0 protocol handlers, and JS syntax.
// Run: node --test apps/browser-extension/background.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const DIR = path.dirname(fileURLToPath(import.meta.url));
const bgPath = path.join(DIR, "background.js");
const bg = fs.readFileSync(bgPath, "utf8");

test("background.js parses cleanly", () => {
  execFileSync(process.execPath, ["--check", bgPath]);
});

test("usage sharing defaults to off and deletes usageId when disabled", () => {
  assert.match(bg, /DEFAULTS\s*=\s*\{[^}]*shareUsage:\s*false/);
  assert.match(bg, /if\s*\(!settings\.shareUsage\)/);
  assert.match(bg, /if\s*\(!next\.shareUsage\)\s*await chrome\.storage\.local\.remove\("usageId"\)/);
});

test("v0.6.0 protocol actions and controls are wired", () => {
  for (const token of ['case "wait_load":', 'case "side_step":', 'name === "whoami"', 'case "enabled":', 'case "remove-agent":', 'case "tried-clear":', "reattach("]) {
    assert.ok(bg.includes(token), `background.js includes ${token}`);
  }
});
