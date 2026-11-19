// Unit tests for policy.js: `node --test tests/policy.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { checkRelay, checkNonce, checkRunName, isAllowedTabUrl, isAllowedCdpMethod } from "../policy.js";

const U = "0b6c0f3e-2a7d-4d3c-9a43-0a1b2c3d4e5f";

test("relay: loopback ws with /ext/<uuid> only", () => {
  assert.equal(checkRelay(`ws://127.0.0.1:9000/ext/${U}`), null);
  assert.equal(checkRelay(`ws://[::1]:9000/ext/${U}`), null);
  for (const bad of [
    `ws://localhost:9000/ext/${U}`, `ws://127.0.0.2:9000/ext/${U}`, `ws://0.0.0.0:9000/ext/${U}`,
    `ws://192.168.1.5:9000/ext/${U}`, `ws://127.0.0.1.evil.com:9000/ext/${U}`, `wss://127.0.0.1:9000/ext/${U}`,
    `http://127.0.0.1:9000/ext/${U}`, `ws://127.0.0.1/ext/${U}`, `ws://127.0.0.1:9000/ext/${U}/x`,
    `ws://127.0.0.1:9000/ext/nope`, `ws://127.0.0.1:9000/ext/${U}?a`, `ws://127.0.0.1:9000/ext/${U}#a`,
    `ws://a@127.0.0.1:9000/ext/${U}`, `ws://2130706433:9000/ext/zzz`, "", null, "nonsense",
  ]) assert.notEqual(checkRelay(bad), null, bad);
});

test("nonce and run name", () => {
  assert.equal(checkNonce("abcdefghijklmnop"), null);
  assert.notEqual(checkNonce("short"), null);
  assert.notEqual(checkNonce("abcdefghijklmnop<"), null);
  assert.equal(checkRunName("login works"), null);
  assert.notEqual(checkRunName(" "), null);
  assert.notEqual(checkRunName("x".repeat(201)), null);
});

test("tab urls", () => {
  for (const ok of ["http://a.test/", "https://a.test/x", "file:///tmp/a.html", "about:blank"]) assert.ok(isAllowedTabUrl(ok), ok);
  for (const bad of ["chrome://settings", "edge://settings", "devtools://devtools/x", "chrome-extension://abc/x.html",
    "about:srcdoc", "about:blank#x", "javascript:1", "data:text/html,x", "view-source:http://a.test", "", undefined]) assert.ok(!isAllowedTabUrl(bad), String(bad));
});

test("cdp allow-list", () => {
  for (const ok of ["Page.navigate", "Runtime.evaluate", "DOM.getDocument", "Input.dispatchMouseEvent", "Emulation.setDeviceMetricsOverride",
    "Log.enable", "Network.enable", "Network.disable", "Overlay.highlightNode", "Accessibility.getFullAXTree", "CSS.getComputedStyleForNode"]) assert.ok(isAllowedCdpMethod(ok), ok);
  for (const bad of ["Target.getTargets", "Browser.close", "Storage.clearDataForOrigin", "Network.getAllCookies", "Network.getCookies",
    "Network.setCookie", "Network.setCookies", "Network.getResponseBody", "SystemInfo.getInfo", "Accessibility.enable", "Fetch.enable",
    "Page", "Page.", "page.navigate", "Page.navigate.x", "__proto__.x", "", null]) assert.ok(!isAllowedCdpMethod(bad), String(bad));
});
