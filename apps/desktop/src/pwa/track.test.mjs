// Tests for track.ts: the phone app's usage counts go to Analite site commonshell-pwa,
// only after the person turns them on, and turning them off deletes the random ID.
// Run: node --test apps/desktop/src/pwa/track.test.mjs (Node 24 strips track.ts's types).
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";

const store = new Map();
globalThis.localStorage = {
  getItem: (k) => (store.has(k) ? store.get(k) : null),
  setItem: (k, v) => store.set(k, String(v)),
  removeItem: (k) => store.delete(k),
};
globalThis.document = { addEventListener() {}, visibilityState: "visible" };
globalThis.location = { hostname: "app.commonshell.com", port: "" };
const sent = [];
globalThis.fetch = async (url, init) => {
  sent.push({ url, body: JSON.parse(init.body) });
  return { ok: true };
};

const { track, flush, setSurface, setUsageOn, usageOn } = await import("./track.ts");
setSurface("pwa");

beforeEach(() => {
  setUsageOn(false);
  sent.length = 0;
});

test("usage counts are off until the person turns them on", async () => {
  assert.equal(usageOn(), false);
  track("pwa_opened", { display: "browser" });
  await flush();
  assert.equal(sent.length, 0, "no request");
  assert.equal(store.has("cs.usage.id"), false, "no ID made");
});

test("once on, a batch goes to Analite under site commonshell-pwa", async () => {
  setUsageOn(true);
  track("pwa_opened", { display: "installed" });
  await flush();
  assert.equal(sent.length, 1);
  assert.equal(sent[0].url, "https://app.analite.dev/collect/batch");
  assert.equal(sent[0].body.sid, "commonshell-pwa");
  const [hit] = sent[0].body.hits;
  assert.equal(hit.e, "pwa_opened");
  assert.equal(hit.pf, "pwa");
  assert.deepEqual(JSON.parse(hit.ep), { display: "installed" });
  assert.match(hit.uid, /^[0-9a-f]{32}$/);
});

test("turning counts off deletes the ID and drops what was queued", async () => {
  setUsageOn(true);
  track("message_sent");
  assert.equal(store.has("cs.usage.id"), true);
  setUsageOn(false);
  assert.equal(store.has("cs.usage.id"), false);
  assert.equal(store.has("cs.usage.on"), false);
  await flush();
  assert.equal(sent.length, 0);
});
