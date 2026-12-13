import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./DashboardStrip.tsx", import.meta.url), "utf8");

test("DashboardStrip labels today's and all-time tokens saved as estimates with period", () => {
  assert.match(source, /Estimated tokens saved today/);
  assert.match(source, /≈ \{tokens\(saved\)\}/);
  assert.match(source, /≈ \{tokens\(data\.total\.saved_est_tokens\)\} all time/);
  assert.match(source, /~3,000 tokens per memory reuse/);
  assert.match(source, /~2,000 per \.side test run/);
});
