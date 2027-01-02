// What the window must keep doing; the rest is clicked through in
// tests/assistant.side. Run: node --test apps/desktop/src/components/AssistantPanel.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./AssistantPanel.tsx", import.meta.url), "utf8");

test("a refresh never clears what failed, only that the Mac was away", () => {
  const load = source.slice(source.indexOf("const load = useCallback"), source.indexOf("void load();"));
  assert.match(load, /setOffline\(null\)/);
  assert.doesNotMatch(load, /setError\(/);
});

test("a card is seen only while the window is in front", () => {
  assert.match(source, /document\.visibilityState !== "visible" \|\| !document\.hasFocus\(\)/);
});

test("a gate card always offers the exact command", () => {
  assert.match(source, /d\.kind === "gate" && d\.detail/);
  assert.match(source, /Exactly what runs/);
});
