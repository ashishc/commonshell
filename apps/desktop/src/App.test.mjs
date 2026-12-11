import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");

test("App serializes settings saves and flushes saveQueueRef before creating sessions", () => {
  assert.match(source, /const saveQueueRef = useRef<Promise<void>>\(Promise\.resolve\(\)\);/);
  assert.match(source, /const saveSeqRef = useRef\(0\);/);
  assert.match(source, /await saveQueueRef\.current;/);
  assert.match(source, /onPatch=\{savePatch\}/);
});

test("App reconciles session events against snapshots and invalidates stale lists on mutations", () => {
  assert.match(source, /void sessionEventsReady\(\)\s*\n\s*\.then\(\(\) => sessions\.list\(\)\)/);
  assert.match(source, /setList\(\(prev\) => reconciler\.applyEvent\(prev, e\)\)/);
  assert.match(source, /setList\(\(prev\) => reconciler\.reconcileList\(prev, r\.sessions\)\)/);
  assert.match(source, /setList\(\(prev\) => reconciler\.upsert\(prev, s\)\)/);
  // Mutations bump listSeqRef so an earlier in-flight list() cannot overwrite newer state.
  const bumps = source.match(/\+\+listSeqRef\.current/g) ?? [];
  assert.ok(bumps.length >= 7, `expected listSeqRef bumps on list & mutations, found ${bumps.length}`);
});
