// What a push shows and where a tap goes, on the real worker with a fake
// browser. Run: node --test tests/sw.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = readFileSync(new URL("../apps/desktop/pwa-public/sw.js", import.meta.url), "utf8");

function worker(windows = []) {
  const on = {};
  const shown = [];
  const went = [];
  const self = {
    addEventListener: (name, f) => (on[name] = f),
    registration: { showNotification: async (title, options) => shown.push({ title, ...options }) },
    clients: { matchAll: async () => windows, openWindow: async (url) => went.push(url) },
  };
  vm.runInNewContext(source, { self, URL, caches: {}, fetch: () => {} });
  const fire = async (name, event) => {
    let done;
    on[name]({ waitUntil: (p) => (done = p), ...event });
    await done;
  };
  const push = (data) => fire("push", { data: { json: () => data } });
  const tap = (data) => fire("notificationclick", { notification: { data, close: () => {} } });
  return { push, tap, shown, went };
}

test("each card has one notification, apart from its session's", async () => {
  const w = worker();
  await w.push({ title: "Shop", body: "Merge PR 12 into main?", card: "d1" });
  await w.push({ title: "Claude", body: "Done", id: "s1" });
  assert.deepEqual(w.shown.map((n) => n.tag), ["card-d1", "session-s1"]);
  assert.equal(w.shown[0].data.card, "d1");
});

test("nothing is shown while the app is on screen", async () => {
  const w = worker([{ visibilityState: "visible", focused: true }]);
  await w.push({ title: "Shop", card: "d1" });
  assert.equal(w.shown.length, 0);
});

test("a tap opens the card, the session, or the app", async () => {
  const w = worker();
  await w.tap({ card: "d/1", id: null });
  await w.tap({ id: "s1", card: null });
  await w.tap(null);
  assert.deepEqual(w.went, ["/#assistant=d%2F1", "/#session=s1", "/"]);
});

test("a tap with the app open goes there in the same window", async () => {
  const went = [];
  const open = { navigate: async (url) => went.push(url) };
  open.focus = async () => open;
  const w = worker([open]);
  await w.tap({ card: "d1" });
  await w.tap({});
  assert.deepEqual(went, ["/#assistant=d1"]);
  assert.deepEqual(w.went, []);
});
