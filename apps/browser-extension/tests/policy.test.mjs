// Unit tests for policy.js: `node --test tests/policy.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { checkNonce, checkRunName, checkRelayUrl, isAllowedTabUrl, isAllowedCdpMethod, parsePairCode } from "../policy.js";

test("nonce and run name", () => {
  assert.equal(checkNonce("A".repeat(16)), null);
  assert.equal(checkNonce("a-_0".repeat(32)), null);
  for (const bad of ["short", "x".repeat(129), "has space aaaaaaaaaa", "ü".repeat(20), null, 5]) assert.notEqual(checkNonce(bad), null, String(bad));
  assert.equal(checkRunName("Checkout works"), null);
  for (const bad of ["", "   ", "x".repeat(201), null]) assert.notEqual(checkRunName(bad), null, String(bad));
});

test("tab urls: http, https, file and exactly about:blank", () => {
  for (const ok of ["https://example.com/", "http://127.0.0.1:8080/x", "file:///tmp/a.html", "about:blank"]) assert.ok(isAllowedTabUrl(ok), ok);
  for (const bad of ["chrome://settings", "chrome-extension://abc/x.html", "devtools://devtools", "about:config", "about:blank#x", "javascript:alert(1)", "data:text/html,x", "view-source:https://a", "", null]) {
    assert.ok(!isAllowedTabUrl(bad), String(bad));
  }
});

test("cdp allow-list", () => {
  for (const ok of ["Page.navigate", "Runtime.evaluate", "DOM.getDocument", "Input.dispatchMouseEvent", "Network.enable", "Accessibility.getFullAXTree"]) assert.ok(isAllowedCdpMethod(ok), ok);
  for (const bad of ["Network.getAllCookies", "Network.getCookies", "Network.getResponseBody", "Storage.getCookies", "Target.createTarget", "Browser.close", "Fetch.enable", "Accessibility.getPartialAXTree", "Page", "Page.", ".x", "Page.navigate.x", "", null]) {
    assert.ok(!isAllowedCdpMethod(bad), String(bad));
  }
});

test("pairing codes", () => {
  const code = "cs1.eyJhZGRyIjp7ImlkIjoiYTllNDc0NWE4MTJlNTQxZWRlMDE1NmJlNmI4OGU1NmQ5";
  assert.equal(parsePairCode(code), code);
  assert.equal(parsePairCode(`  ${code}\n`), code);
  assert.equal(parsePairCode(`https://app.commonshell.com/#pair=${code}`), code);
  assert.equal(parsePairCode(code.replace("cs1.", "pf1.")), code.replace("cs1.", "pf1."));
  for (const bad of ["", null, "cs1.", "cs1.short", "hello", "cs2." + code.slice(4), code + " x", code + "<script>"]) {
    assert.equal(parsePairCode(bad), null, String(bad));
  }
});

test("own relay URLs are https, or http on this computer", () => {
  assert.equal(checkRelayUrl("https://relay.example.com"), null);
  assert.equal(checkRelayUrl("http://127.0.0.1:3340"), null);
  assert.equal(checkRelayUrl("http://localhost:3340/"), null);
  assert.match(checkRelayUrl("http://relay.example.com"), /https/);
  assert.match(checkRelayUrl("wss://relay.example.com"), /https/);
  assert.match(checkRelayUrl("relay.example.com"), /URL/);
  assert.match(checkRelayUrl(undefined), /URL/);
});
