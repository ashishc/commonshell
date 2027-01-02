// Run: node --test apps/desktop/src/apps.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./apps.ts", import.meta.url), "utf8");
const apps = [...source.matchAll(/\{ id: "(\w+)", label: "([^"]+)".*\}/g)].map((m) => ({ id: m[1], label: m[2], line: m[0] }));

test("every app id has one entry", () => {
  const ids = source.match(/type AppId = ([^;]+);/)[1].match(/\w+/g);
  assert.deepEqual(apps.map((a) => a.id).sort(), [...ids].sort());
});

test("the assistant comes first, on the toolbar and as a phone tab", () => {
  assert.equal(apps[0].id, "assistant");
  assert.match(apps[0].line, /pinned: true/);
  assert.match(apps[0].line, /tab: true/);
});
