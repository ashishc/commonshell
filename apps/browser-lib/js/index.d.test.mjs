// Side-file test for index.d.ts: what it declares is what index.mjs exports.
import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";
import * as client from "./index.mjs";

test("every function and class the types declare exists", () => {
  const types = fs.readFileSync(new URL("./index.d.ts", import.meta.url), "utf8");
  const names = [...types.matchAll(/^export (?:declare )?(?:async )?(?:function|class|const) (\w+)/gm)].map((m) => m[1]);
  assert.ok(names.includes("connect"), "found the declarations: " + names);
  for (const n of names) assert.equal(typeof client[n], "function", n);
});
