import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./SettingsPanel.tsx", import.meta.url), "utf8");

test("SettingsPanel returns onPatch promise for phone web URL and keeps Save mounted while saving", () => {
  assert.match(source, /onPatch: \(patch: Partial<Settings>\) => void \| Promise<void>;/);
  assert.match(source, /return props\.onPatch\(\{ phone_web_url: url \}\);/);
  assert.match(source, /\{\(dirty \|\| saving \|\| error\) && \(/);
  assert.match(source, /\{\(dirty \|\| saving\) && \(/);
});
