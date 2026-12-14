// Side-file test for client/index.mjs.
// Run: node --test apps/browser-extension/client/index.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { connect, mcp, serveLines } from "./index.mjs";

test("client/index.mjs exports connect, mcp, and serveLines and validates codes", async () => {
  assert.equal(typeof connect, "function");
  assert.equal(typeof mcp, "function");
  assert.equal(typeof serveLines, "function");
  await assert.rejects(connect("invalid"), /csb1\./);
});
