// Side-file test for ui.css (Commonshell light/dark tokens).
// Run: node --test apps/browser-extension/ui.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DIR = path.dirname(fileURLToPath(import.meta.url));
const css = fs.readFileSync(path.join(DIR, "ui.css"), "utf8");

test("ui.css defines Commonshell light and dark color tokens", () => {
  for (const token of ["--canvas:", "--surface:", "--fg:", "--accent:", "--ink-fg:", "prefers-color-scheme: dark"]) {
    assert.ok(css.includes(token), `ui.css defines ${token}`);
  }
});
