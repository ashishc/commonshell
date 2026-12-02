// The popup's tool list matches the MCP server's: `node --test tests/tools.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { TOOLS } from "../tools.js";
import { TOOLS as SERVER } from "../../browser-mcp/server.mjs";

test("popup lists the server's tools", () => {
  assert.deepEqual(TOOLS.map((t) => t[0]), SERVER.map((t) => t.name));
});
