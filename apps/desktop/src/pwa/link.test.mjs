// Run: node --test apps/desktop/src/pwa/link.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./link.ts", import.meta.url), "utf8");

test("the log names which assistant call ran, never what was said in it", () => {
  const line = source.split("\n").find((l) => l.includes("const what = memory ?"));
  assert.match(line, /name === "assistant"/);
  assert.match(line, /args\?\.name/);
  assert.doesNotMatch(line, /stringify|args\?\.args|args\.args/);
});
