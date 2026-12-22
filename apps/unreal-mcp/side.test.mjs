// Side-file test for side.mjs. Run: node --test apps/unreal-mcp/side.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { parseLocator, runSide } from "./side.mjs";

// A game with one door; `calls` is what the runner did to it.
function game({ playing = false, props = { bIsOpen: false } } = {}) {
  const g = {
    playing, props, labels: ["Door"], calls: [], log: "",
    play: async (action) => { g.calls.push(action); g.playing = action === "start"; },
    status: async () => ({ playing: g.playing }),
    openLevel: async (path) => { g.calls.push(`open ${path}`); },
    console: async (cmd) => { g.calls.push(cmd); g.log += `${cmd}\n`; },
    actorExists: async (label) => g.labels.includes(label),
    property: async (label, name) => g.props[name],
    screenshot: async (name) => { g.calls.push(`shot ${name}`); return `/tmp/${name}.png`; },
    logMark: async () => g.log.length,
    logSince: async (mark) => g.log.slice(mark),
  };
  return g;
}
const file = (...steps) => ({ version: "2.0", name: "f", url: "unreal://Demo", tests: [{ name: "t", commands: steps.map(([command, target = "", value = ""]) => ({ command, target, value })) }] });
const fast = { implicitMs: 40, pollMs: 5 };
const run = (g, ...steps) => runSide(file(...steps), g, fast);

test("a locator is actor=<label>, with @property for asserts", () => {
  assert.deepEqual(parseLocator("actor=Front Door"), { label: "Front Door", property: undefined });
  assert.deepEqual(parseLocator("actor=Door@light.intensity"), { label: "Door", property: "light.intensity" });
  assert.throws(() => parseLocator("css=.door"), /actor=/);
});

test("a passing run reports every step", async () => {
  const g = game();
  const r = await run(g, ["open", "/Game/Maps/A"], ["play"], ["waitForElementPresent", "actor=Door", "100"], ["assertText", "actor=Door@bIsOpen", "false"], ["captureScreenshot", "door"], ["stop"]);
  assert.equal(r.passed, true);
  assert.deepEqual(r.tests[0].steps.map((s) => s.status), Array(6).fill("passed"));
  assert.equal(r.tests[0].steps[4].file, "/tmp/door.png");
  assert.deepEqual(g.calls, ["open /Game/Maps/A", "start", "shot door", "stop"]);
});

test("a failed step says expected and actual, skips the rest, and the game is stopped", async () => {
  const g = game();
  const r = await run(g, ["play"], ["assertText", "actor=Door@bIsOpen", "true"], ["captureScreenshot", "x"]);
  assert.equal(r.passed, false);
  assert.deepEqual(r.tests[0].steps.map((s) => s.status), ["passed", "failed", "skipped"]);
  assert.match(r.tests[0].steps[1].error, /expected "true", got "false"/);
  assert.equal(g.playing, false);
  assert.match(r.learning, /assertText actor=Door@bIsOpen.*expected "true", got "false"/);
});

test("a game the person started is left running", async () => {
  const g = game({ playing: true });
  await run(g, ["play"], ["assertElementPresent", "actor=Door"]);
  assert.equal(g.playing, true);
});

test("asserts retry, so a value that arrives late passes", async () => {
  const g = game();
  setTimeout(() => { g.props.bIsOpen = true; }, 15);
  assert.equal((await run(g, ["assertText", "actor=Door@bIsOpen", "true"])).passed, true);
});

test("absent actors: present fails, not-present passes", async () => {
  assert.equal((await run(game(), ["assertElementPresent", "actor=Ghost"])).passed, false);
  assert.equal((await run(game(), ["assertElementNotPresent", "actor=Ghost"])).passed, true);
  assert.equal((await run(game(), ["waitForElementNotPresent", "actor=Door", "20"])).passed, false);
});

test("log asserts only see lines written since the test started", async () => {
  const g = game();
  g.log = "old crash\n";
  assert.equal((await run(g, ["console", "OpenDoor"], ["assertLogPresent", "OpenDoor"], ["assertLogNotPresent", "old crash"])).passed, true);
  assert.equal((await run(g, ["console", "boom"], ["assertLogNotPresent", "boom"])).passed, false);
});

test("an unknown command fails with the list of known ones; // steps are off", async () => {
  const r = await run(game(), ["//click", "actor=Door"], ["dragAndDrop", "actor=Door"]);
  assert.equal(r.tests[0].steps[0].status, "skipped");
  assert.match(r.tests[0].steps[1].error, /unknown command dragAndDrop.*assertText/);
});

test("one test by name; a wrong name or an empty file is an error, not a pass", async () => {
  const two = { ...file(["stop"]), tests: [{ name: "a", commands: [{ command: "stop" }] }, { name: "b", commands: [{ command: "nope" }] }] };
  assert.equal((await runSide(two, game(), { ...fast, only: "a" })).passed, true);
  await assert.rejects(runSide(two, game(), { ...fast, only: "c" }), /no test called "c".*a, b/);
  await assert.rejects(runSide({ tests: [] }, game(), fast), /no tests/);
  await assert.rejects(runSide(file(), game(), fast), /"t" has no steps/);
});
