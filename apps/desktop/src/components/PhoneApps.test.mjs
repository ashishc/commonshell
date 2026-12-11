import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./PhoneApps.tsx", import.meta.url), "utf8");

test("PhoneSettingsApp serializes optimistic settings saves via saveQueueRef and saveSeqRef", () => {
  assert.match(source, /const settingsRef = useRef<Settings \| null>\(null\);/);
  assert.match(source, /const saveQueueRef = useRef<Promise<void>>\(Promise\.resolve\(\)\);/);
  assert.match(source, /const saveSeqRef = useRef\(0\);/);
  assert.match(source, /if \(saveSeqRef\.current === 0\) applySettings\(r\.settings\);/);
  assert.match(source, /const cur = settingsRef\.current;/);
});
