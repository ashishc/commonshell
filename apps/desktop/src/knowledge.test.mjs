import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./knowledge.ts", import.meta.url), "utf8");

test("Tally exposes estimated savings breakdown fields for memory reuses and .side runs", () => {
  assert.match(source, /\bmemory_reuses\?:\s*number;/);
  assert.match(source, /\bmemory_saved_tokens\?:\s*number;/);
  assert.match(source, /\bside_runs\?:\s*number;/);
  assert.match(source, /\bside_saved_tokens\?:\s*number;/);
  assert.match(source, /\bsaved_est_tokens:\s*number;/);
});
