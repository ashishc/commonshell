// Unit tests for policy.js: `node --test tests/policy.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { checkNonce, checkRunName, checkFrom, checkRelayUrl, checkHereUrl, checkMachine, checkIps } from "../policy.js";

test("nonce and run name", () => {
  assert.equal(checkNonce("A".repeat(16)), null);
  assert.equal(checkNonce("a-_0".repeat(32)), null);
  for (const bad of ["short", "x".repeat(129), "has space aaaaaaaaaa", "ü".repeat(20), null, 5]) assert.notEqual(checkNonce(bad), null, String(bad));
  assert.equal(checkRunName("Checkout works"), null);
  for (const bad of ["", "   ", "x".repeat(201), null]) assert.notEqual(checkRunName(bad), null, String(bad));
});

test("from", () => {
  for (const ok of [undefined, null, "Claude Code", "x".repeat(80)]) assert.equal(checkFrom(ok), null, String(ok));
  for (const bad of ["", "  ", "x".repeat(81), 5]) assert.notEqual(checkFrom(bad), null, String(bad));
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

test("whoami: only a 127.0.0.1 check URL, and a short machine name", () => {
  assert.equal(checkHereUrl("http://127.0.0.1:5123/" + "a".repeat(32)), null);
  for (const bad of ["http://localhost:5123/" + "a".repeat(32), "https://127.0.0.1:5123/" + "a".repeat(32), "http://127.0.0.1:5123/short", "http://127.0.0.1:5123/" + "a".repeat(32) + "?x", "http://10.0.0.1:80/" + "a".repeat(32), undefined])
    assert.ok(checkHereUrl(bad), String(bad));
  assert.equal(checkMachine("my-mac"), null);
  for (const bad of ["", " ", "x".repeat(81), 5, undefined]) assert.ok(checkMachine(bad), String(bad));
  assert.equal(checkIps(["192.168.1.20", "2001:db8::5"]), null);
  assert.equal(checkIps([]), null);
  for (const bad of [["<b>"], ["192.168.1.20 x"], ["x".repeat(46)], Array(9).fill("10.0.0.1"), "10.0.0.1", [5], undefined]) assert.ok(checkIps(bad), JSON.stringify(bad));
});
