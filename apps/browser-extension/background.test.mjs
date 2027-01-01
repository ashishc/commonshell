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

test("the page gets a still label that CSP can't block and that expires; only the icon blinks", () => {
  const mark = bg.slice(bg.indexOf("const BANNER = `"), bg.indexOf("function banner("));
  assert.doesNotMatch(mark, /innerHTML|<style|animate|border'/);
  assert.match(mark, /setTimeout\(\(\) => h\.remove\(\)/);
  const ms = (name) => Number(new RegExp(`${name} = (\\d+)`).exec(bg)[1]);
  assert.ok(ms("MARK_EXPIRES_MS") > 2 * ms("MARK_RENEW_MS"), "renewed well before it expires");
});

test("the toolbar icon is in use for a run, and not after it", () => {
  assert.equal(bg.match(/\binUse\(run\.from\)/g)?.length, 1);
  assert.equal(bg.match(/\binUse\(null\)/g)?.length, 2, "cleared when a run ends and when the worker restarts");
  assert.doesNotMatch(bg, /"TEST"/);
});
