// The assistant's list logic. Run: node --test apps/desktop/src/assistant.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { ago, holdNews, line, moved, parts } from "./assistant.ts";

const step = (id, state = "todo", owner = "worker") => ({ id, state, owner, title: id });

test("the checklist reads: yours, now, next, done", () => {
  const p = parts([step("a", "done"), step("b", "check"), step("c"), step("d", "todo", "you"), step("e", "skipped"), step("f", "now")]);
  const ids = (l) => l.map((s) => s.id).join("");
  assert.deepEqual([ids(p.yours), ids(p.now), ids(p.next), ids(p.done)], ["d", "bf", "c", "ae"]);
});

test("a step moves in front of another, or to the end, and none is lost", () => {
  const s = [step("a"), step("b"), step("c")];
  assert.deepEqual(moved(s, "c", "a"), ["c", "a", "b"]);
  assert.deepEqual(moved(s, "a", null), ["b", "c", "a"]);
  assert.deepEqual(moved(s, "a", "gone"), ["b", "c", "a"]);
});

test("news stays while it's read, and never grows past three lines", () => {
  const f = (id) => ({ id });
  const held = holdNews([], [f(1), f(2)]);
  assert.deepEqual(holdNews(held, []).map((x) => x.id), [1, 2]);
  assert.deepEqual(holdNews(held, [f(2), f(3), f(4)]).map((x) => x.id), [1, 2, 3]);
});

test("one line says where a project is", () => {
  const p = { state: "working", headline: "Adding refunds", busy: true, wake_at: null };
  assert.equal(line(p), "Adding refunds");
  assert.equal(line({ ...p, state: "paused" }), "Paused");
  assert.match(line({ ...p, state: "waiting", headline: "CI is running", wake_at: 1_800_000_000 }), /^CI is running · looks again at /);
  assert.equal(line({ ...p, headline: "", busy: false }), "Starting");
});

test("times are short", () => {
  assert.deepEqual([ago(0, 720), ago(0, 7200), ago(0, 260_000), ago(10, 0)], ["12 min", "2 h", "3 days", "0 min"]);
});
