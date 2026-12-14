// Side-file test for client/server.mjs.
// Run: node --test apps/browser-extension/client/server.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { TOOLS } from "./server.mjs";
import { TOOLS as MCP_TOOLS } from "../../browser-mcp/server.mjs";

test("client/server.mjs matches apps/browser-mcp/server.mjs tools", () => {
  assert.deepEqual(TOOLS.map((t) => t.name), MCP_TOOLS.map((t) => t.name));
  assert.ok(TOOLS.some((t) => t.name === "browser_navigate"));
});
