// Run: node --test apps/desktop/src/components/TitleBar.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./TitleBar.tsx", import.meta.url), "utf8");

test("the Assistant button opens it, and is lit only while cards wait", () => {
  assert.match(source, /assistant: \(\) => props\.onView\("assistant"\)/);
  assert.match(source, /led=\{a\.id === "assistant" && waiting > 0 \? "on" : undefined\}/);
});
