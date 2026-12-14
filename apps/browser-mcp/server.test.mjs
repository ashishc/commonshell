// Side-file test for apps/browser-mcp/server.mjs.
// Run: node --test apps/browser-mcp/server.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { TOOLS } from "./server.mjs";
import { TOOLS as POPUP_TOOLS } from "../browser-extension/tools.js";

test("apps/browser-mcp/server.mjs exposes the full v0.6.0 tool list", () => {
  assert.deepEqual(TOOLS.map((t) => t.name), POPUP_TOOLS.map((t) => t[0]));
  const start = TOOLS.find((t) => t.name === "browser_start");
  assert.ok(start.inputSchema.properties.urlContains, "browser_start supports urlContains");
  assert.ok(start.inputSchema.properties.tab, "browser_start supports tab");
});
