import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./PhoneApp.tsx", import.meta.url), "utf8");

test("PhoneApp strips cached rev from localStorage and resets reconciler on phone-resync", () => {
  assert.match(source, /readJson<SessionInfo\[\]>\(listKey\)\?\.map\(\(\{ rev: _rev, \.\.\.rest \}\) => rest\)/);
  assert.match(source, /listen\("phone-resync", \(\) => \{\s*\n\s*reconciler\.reset\(\);/);
});

test("PhoneApp reconciles list snapshots, live events, create, reopen, and close", () => {
  assert.match(source, /reconciler\.reconcileList\(prev \?\? \[\], r\.sessions\)/);
  assert.match(source, /reconciler\.applyEvent\(p, e\)/);
  assert.match(source, /reconciler\.upsert\(p \?\? \[\], s\)/);
  assert.match(source, /reconciler\.forget\(id\)/);
});
