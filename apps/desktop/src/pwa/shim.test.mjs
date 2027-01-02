// Run: node --test apps/desktop/src/pwa/shim.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./shim.ts", import.meta.url), "utf8");

test("the assistant is answered by the Mac, and its errors are text", () => {
  const at = source.indexOf('case "assistant":');
  assert.ok(at > 0);
  const body = source.slice(at, at + 200);
  assert.match(body, /return await link\.run\("assistant", args\)/);
  assert.match(body, /throw text\(e\)/);
});
