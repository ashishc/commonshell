// Side-file test for editor.js and editor.css.
// Run: node --test apps/browser-extension/editor.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const DIR = path.dirname(fileURLToPath(import.meta.url));
const editorJsPath = path.join(DIR, "editor.js");
const editorJs = fs.readFileSync(editorJsPath, "utf8");
const editorCss = fs.readFileSync(path.join(DIR, "editor.css"), "utf8");

test("editor.js parses cleanly and uses CSS tokens", () => {
  execFileSync(process.execPath, ["--check", editorJsPath]);
  assert.ok(editorJs.includes("var(--ink-fg)"), "editor.js uses --ink-fg token");
});

test("editor.css uses Commonshell color tokens", () => {
  assert.ok(editorCss.includes("var(--"), "editor.css references CSS variables");
  assert.ok(!editorCss.includes("#6d28d9"), "no legacy hardcoded purple");
});
