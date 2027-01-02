// Run: node --test apps/desktop/src/pwa/main.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./main.tsx", import.meta.url), "utf8");

test("a tapped card opens the assistant on it, also when the app is open", () => {
  assert.match(source, /hash\.get\("assistant"\)/);
  assert.match(source, /setItem\("cs\.assistant\.card", card\)/);
  assert.match(source, /setItem\("cs\.phone\.tab", "assistant"\)/);
  const reload = new RegExp(source.match(/if \(\/(.+)\/\.test\(location\.hash\)\) location\.reload/)[1]);
  assert.ok(reload.test("#assistant=d1") && reload.test("#session=s1"));
  assert.ok(!reload.test("#") && !reload.test("#pair=x"));
});
