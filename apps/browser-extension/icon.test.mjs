// Side-file test for icon.js: the icon pulses while in use and goes back after.
// Run: node --test apps/browser-extension/icon.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const calls = [];
const log = (name) => async (arg) => { calls.push([name, arg]); };
globalThis.chrome = {
  runtime: { getURL: (p) => p },
  action: { setIcon: log("icon"), setBadgeText: log("badge"), setBadgeBackgroundColor: log("color"), setTitle: log("title") },
};
globalThis.fetch = async () => ({ blob: async () => "png" });
globalThis.createImageBitmap = async () => "img";
globalThis.OffscreenCanvas = class {
  getContext() {
    let glow = 0;
    return { clearRect() {}, drawImage() {}, beginPath() {}, roundRect() {}, fill() {}, stroke() { glow = this.globalAlpha; }, getImageData: () => `glow ${glow.toFixed(2)}` };
  }
};
const { inUse, FRAME_MS } = await import("./icon.js");
const icons = () => calls.filter((c) => c[0] === "icon");
const last = (name) => calls.filter((c) => c[0] === name).at(-1)[1];
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

test("pulses with a badge and a name while in use, then goes back and stays still", async () => {
  await inUse("Claude Code");
  await wait(FRAME_MS * 5);
  assert.equal(last("badge").text, "USE");
  assert.equal(last("title").title, "In use by Claude Code");
  assert.ok(new Set(icons().map((c) => c[1].imageData[16])).size >= 3, "different frames");
  await inUse(null);
  const n = icons().length;
  await wait(FRAME_MS * 3);
  assert.equal(icons().length, n, "no more frames");
  assert.equal(last("badge").text, "");
  const { action } = JSON.parse(fs.readFileSync(new URL("manifest.json", import.meta.url), "utf8"));
  assert.equal(last("title").title, action.default_title);
  assert.deepEqual(last("icon").path, action.default_icon);
});

test("a run that ends while the frames load leaves no pulse", async () => {
  const again = await import("./icon.js?fresh");
  const starting = again.inUse("A");
  await again.inUse(null);
  await starting;
  const n = icons().length;
  await wait(FRAME_MS * 3);
  assert.equal(icons().length, n);
});
