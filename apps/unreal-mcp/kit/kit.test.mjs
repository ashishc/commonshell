// Checks the kit holds together. Run: node --test apps/unreal-mcp/kit/kit.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { runSide } from "../side.mjs";

const at = (p) => new URL(p, import.meta.url);
const read = (p) => readFileSync(at(p), "utf8");
const sides = readdirSync(at("tests/commonshell")).filter((f) => f.endsWith(".side"));
const fast = { implicitMs: 30, pollMs: 5 };

// The rule of Last Light's room 1: a bridge at x=0, a wall at x=-100, a lamp that reaches 500.
function room1({ wall = true } = {}) {
  let lamp = 5000, playing = false, log = "";
  return {
    play: async (a) => { playing = a === "start"; lamp = 5000; },
    status: async () => ({ playing }),
    openLevel: async () => {},
    console: async (c) => { lamp = Number(/^MoveLamp 1 (\S+)/.exec(c)[1]); },
    actorExists: async (l) => l === "Bridge1",
    property: async () => Math.abs(lamp) < 500 && !(wall && lamp < -100),
    screenshot: async (n) => n, logMark: async () => 0, logSince: async () => log,
  };
}
const quick = (side) => ({ ...side, tests: side.tests.map((t) => ({ ...t, commands: t.commands.map((c) => (c.command === "pause" ? { ...c, target: "1" } : c)) })) });

test("room1.side passes when the rule holds and fails when light goes through walls", async () => {
  const side = quick(JSON.parse(read("tests/commonshell/room1.side")));
  const good = await runSide(side, room1(), fast);
  assert.equal(good.passed, true, JSON.stringify(good));
  assert.deepEqual((await runSide(side, room1({ wall: false }), fast)).tests.map((t) => t.passed), [true, false]);
});

test("every .side file has its manual cases beside it", () => {
  assert.ok(sides.length);
  for (const f of sides) {
    assert.ok(JSON.parse(read(`tests/commonshell/${f}`)).tests.length, f);
    assert.ok(existsSync(at(`tests/commonshell/${f.replace(".side", ".md")}`)), f);
  }
});

test("roles and the skill have a matching name and a description, and the skill's links exist", () => {
  const head = (text) => Object.fromEntries(/^---\n([\s\S]*?)\n---/.exec(text)[1].split("\n").map((l) => l.split(/: (.*)/s)));
  const roles = readdirSync(at(".claude/agents"));
  assert.equal(roles.length, 8);
  for (const f of roles) {
    const h = head(read(`.claude/agents/${f}`));
    assert.equal(`${h.name}.md`, f);
    assert.ok(h.description?.length > 40, f);
  }
  const skill = read(".claude/skills/aaa-unreal/SKILL.md");
  assert.equal(head(skill).name, "aaa-unreal");
  for (const [, ref] of skill.matchAll(/`(references\/[^`]+)`/g)) assert.ok(existsSync(at(`.claude/skills/aaa-unreal/${ref}`)), ref);
});

test("MCP servers stay on this computer", () => {
  for (const s of Object.values(JSON.parse(read(".mcp.json")).mcpServers)) if (s.url) assert.equal(new URL(s.url).hostname, "127.0.0.1");
});
