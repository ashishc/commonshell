import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./SavingsChip.tsx", import.meta.url), "utf8");

test("SavingsChip and TokensSavedButton label figures as estimated with period", () => {
  assert.match(source, /≈ \{tokens\(saved\)\} est\. saved today/);
  assert.match(source, /≈ \{tokens\(total\)\} est\. saved all time/);
  assert.match(source, /Estimated \$\{tokens\(saved\)\} tokens saved today/);
  assert.match(source, /Estimated \$\{tokens\(total\)\} tokens saved all time/);
});
