// The popup's tool list matches the MCP server's: `node --test tests/tools.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { TASKS, TOOLS, promptFor } from "../tools.js";
import { TOOLS as SERVER } from "../../browser-mcp/server.mjs";

test("popup lists the server's tools", () => {
  assert.deepEqual(TOOLS.map((t) => t[0]), SERVER.map((t) => t.name));
});

test("each task's prompt has the code, the guide and what the person typed", () => {
  for (const task of Object.keys(TASKS)) {
    const p = promptFor("csb1.x", task, "  pay $& at shop.example ");
    assert.ok(p.includes('mcp("csb1.x")') && p.includes("browser_help") && p.includes("pay $& at shop.example"), p);
    assert.match(promptFor("csb1.x", task), /ask me/i, `${task}: asks when nothing was typed`);
  }
});
