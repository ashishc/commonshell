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
// Node has its own navigator; each test sets the browser it pretends to be.
function asBrowser(userAgent, maxTouchPoints = 0) {
  Object.defineProperty(globalThis, "navigator", { value: { userAgent, maxTouchPoints }, configurable: true });
}
const UA = {
  iphone: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1",
  // iPadOS Safari asks for the desktop site and says Macintosh.
  ipad: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15",
  android: "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
  mac: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
};
asBrowser(UA.iphone);
const sent = [];
globalThis.fetch = async (url, init) => {
  sent.push({ url, body: JSON.parse(init.body) });
  return { ok: true };
};

const { track, flush, setSurface, setUsageOn, usageOn, deviceType } = await import("./track.ts");
setSurface("pwa");

beforeEach(() => {
  asBrowser(UA.iphone);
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
  assert.deepEqual(JSON.parse(hit.ep), { display: "installed", device_type: "pwa-ios" });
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

test("the web app's device type comes from the browser's OS, never the raw user agent", () => {
  const cases = [
    [UA.iphone, 0, "pwa-ios"],
    [UA.ipad, 5, "pwa-ios"],
    [UA.android, 0, "pwa-android"],
    [UA.mac, 0, "pwa-desktop"],
    [UA.windows, 0, "pwa-desktop"],
    ["", 0, "pwa-desktop"],
  ];
  for (const [ua, touch, expected] of cases) {
    asBrowser(ua, touch);
    assert.equal(deviceType(), expected, ua || "no user agent");
  }
});

test("every event carries device_type, events without props included", async () => {
  asBrowser(UA.android);
  setUsageOn(true);
  track("message_sent");
  track("pair_succeeded");
  track("tab_viewed", { tab: "memory" });
  await flush();
  const props = sent[0].body.hits.map((h) => JSON.parse(h.ep));
  assert.deepEqual(props, [
    { device_type: "pwa-android" },
    { device_type: "pwa-android" },
    { tab: "memory", device_type: "pwa-android" },
  ]);
  for (const hit of sent[0].body.hits) {
    assert.equal(JSON.stringify(hit).includes("Pixel"), false, "the user agent itself is not sent");
  }
});

test("the phone apps say app-ios / app-android whatever the browser claims", async () => {
  for (const surface of ["ios", "android"]) {
    // A fresh copy of the module, so its surface is not the web app's.
    const phone = await import(`./track.ts?${surface}`);
    phone.setSurface(surface);
    asBrowser(UA.mac);
    assert.equal(phone.deviceType(), `app-${surface}`);
  }
});
