// Tests for teams.ts: the automatic sharing calls the Team panel makes.
// Run: node --test apps/desktop/src/teams.test.mjs (Node 24 strips the types).
import assert from "node:assert/strict";
import test from "node:test";

const calls = [];
globalThis.window = {
  __TAURI_INTERNALS__: {
    invoke: async (cmd, payload) => {
      calls.push([cmd, payload]);
      return payload.name === "teams_shareable" ? { count: 3 } : { auto_share: payload.args.on };
    },
  },
};
const { teams } = await import("./teams.ts");

test("asks how many learnings would go, and sends the person's choice", async () => {
  assert.equal(await teams.shareable("t1"), 3);
  assert.deepEqual(await teams.setAutoShare(false), { auto_share: false });
  assert.deepEqual(calls, [
    ["api", { name: "teams_shareable", args: { team: "t1" } }],
    ["api", { name: "teams_auto_share", args: { on: false } }],
  ]);
});
