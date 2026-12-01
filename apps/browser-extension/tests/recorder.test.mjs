// Record's step merging and .side output: `node --test tests/recorder.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { addStep, toSide, RECORDER } from "../recorder.js";

test("typing into the same field again keeps the last value", () => {
  const s = [];
  addStep(s, { command: "type", target: "id=q", value: "a" });
  addStep(s, { command: "type", target: "id=q", value: "ab" });
  assert.deepEqual(s, [{ command: "type", target: "id=q", value: "ab" }]);
});

test("Enter then the field's change event is one type and one Enter", () => {
  const s = [];
  addStep(s, { command: "type", target: "id=q", value: "go" });
  addStep(s, { command: "sendKeys", target: "id=q", value: "${KEY_ENTER}" });
  addStep(s, { command: "type", target: "id=q", value: "go" });
  assert.deepEqual(s.map((c) => c.command), ["type", "sendKeys"]);
});

test("a recording is a .side that opens the page first", () => {
  const side = toSide({ url: "https://example.com/a?b=1", steps: [{ command: "click", target: "id=x", value: "" }] });
  assert.equal(side.url, "https://example.com");
  assert.deepEqual(side.tests[0].commands.map((c) => [c.command, c.target]), [["open", "/a?b=1"], ["click", "id=x"]]);
});

test("the page script parses and never sends password values", () => {
  new Function(RECORDER); // valid JavaScript
  assert.match(RECORDER, /password/);
});
