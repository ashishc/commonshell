// Unit tests for policy.js: `node --test tests/policy.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { checkNonce, checkRunName, isAllowedTabUrl, isAllowedCdpMethod, checkFrom, parseDomains, isAllowedPage, isAllowedCommand, checkRelayUrl } from "../policy.js";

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

test("from", () => {
  for (const ok of [undefined, null, "Claude Code", "x".repeat(80)]) assert.equal(checkFrom(ok), null, String(ok));
  for (const bad of ["", "  ", "x".repeat(81), 5]) assert.notEqual(checkFrom(bad), null, String(bad));
});

test("allowed sites", () => {
  assert.deepEqual(parseDomains(" Example.com, *.dev.site\nhttps://app.foo.io/x  bad_domain! ,"), ["example.com", "dev.site", "app.foo.io"]);
  const only = { domains: ["example.com"] };
  for (const ok of ["https://example.com/", "http://www.example.com/a", "about:blank"]) assert.ok(isAllowedPage(ok, only), ok);
  for (const bad of ["https://evil.com/", "https://example.com.evil.com/", "https://notexample.com/", "file:///etc/passwd", "chrome://settings"]) assert.ok(!isAllowedPage(bad, only), bad);
  assert.ok(isAllowedPage("https://any.com/"), "no list: any site");
  assert.ok(!isAllowedPage("chrome://settings"), "not without full access");
  assert.ok(isAllowedPage("chrome://settings", { fullAccess: true }), "full access: any page");
  assert.ok(!isAllowedPage("chrome://settings", { fullAccess: true, domains: ["example.com"] }), "the list applies with full access too");
});

test("full access allows any command", () => {
  assert.ok(!isAllowedCommand("Network.getAllCookies"));
  assert.ok(isAllowedCommand("Network.getAllCookies", { fullAccess: true }));
  assert.ok(!isAllowedCommand("bad", { fullAccess: true }));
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
