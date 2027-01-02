// Tests for analite-uid.js: commonshell.com page views carry an anonymous random uid
// (kept in localStorage, never a cookie), so Analite can count unique, new, active,
// churned and retained visitors; no ID with Global Privacy Control / Do Not Track.
// Run: node --test site/analite-uid.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { webcrypto } from "node:crypto";
import vm from "node:vm";

const SRC = readFileSync(new URL("./analite-uid.js", import.meta.url), "utf8");
const COLLECT = "https://app.analite.dev/collect?p=%2F&h=https%3A%2F%2Fcommonshell.com&r=&sid=commonshell-dp&ht=1";
const DAY = 24 * 60 * 60 * 1000;

/** A fake page: runs analite-uid.js, then returns what each XHR.open and fetch was given. */
function page({ store = new Map(), nav = {}, now = Date.now(), storageThrows = false } = {}) {
  const opened = [];
  const fetched = [];
  class XMLHttpRequest {
    open(method, url) {
      opened.push(url);
    }
  }
  const localStorage = {
    getItem: (k) => { if (storageThrows) throw new Error("blocked"); return store.has(k) ? store.get(k) : null; },
    setItem: (k, v) => { if (storageThrows) throw new Error("blocked"); store.set(k, String(v)); },
    removeItem: (k) => { if (storageThrows) throw new Error("blocked"); store.delete(k); },
  };
  const window = { navigator: nav, localStorage, crypto: webcrypto, XMLHttpRequest };
  window.fetch = function (url, init) {
    assert.equal(this, window, "called as the browser requires (else: Illegal invocation)");
    fetched.push({ url, init });
    return Promise.resolve("reply");
  };
  const DateStub = { now: () => now };
  vm.runInNewContext(SRC, { window, Date: DateStub, Uint8Array, Number, URL });
  const send = (url) => new window.XMLHttpRequest().open("GET", url, true);
  return { opened, send, fetched, fetch: (...a) => window.fetch(...a), store };
}

const uidOf = (url) => new URL(url).searchParams.get("uid");

test("a page view gets a 32-hex uid, and the same one on the next visit", () => {
  const a = page();
  a.send(COLLECT);
  const id = uidOf(a.opened[0]);
  assert.match(id, /^[0-9a-f]{32}$/, "uid Analite accepts (8-64 of A-Za-z0-9_-)");
  assert.match(a.store.get("cs.site.uid"), new RegExp(`^${id}\\.\\d+$`), "kept in localStorage with when it was made");
  const b = page({ store: a.store, now: Date.now() + 10 * DAY });
  b.send(COLLECT);
  assert.equal(uidOf(b.opened[0]), id, "returning visitor keeps the ID");
});

test("a hit sent with fetch gets the same uid as one sent with XMLHttpRequest, options and reply untouched", async () => {
  const p = page();
  p.send(COLLECT);
  const init = { keepalive: true };
  assert.equal(await p.fetch(COLLECT, init), "reply");
  assert.match(uidOf(p.fetched[0].url), /^[0-9a-f]{32}$/);
  assert.equal(uidOf(p.fetched[0].url), uidOf(p.opened[0]));
  assert.equal(p.fetched[0].init, init, "keepalive is what keeps a download click from being lost");
});

test("fetch: other requests, and visitors who opted out, are left alone", async () => {
  const p = page();
  const request = { url: COLLECT };
  await p.fetch("https://example.com/collect?x=1");
  await p.fetch(request);
  assert.deepEqual(p.fetched.map((f) => f.url), ["https://example.com/collect?x=1", request]);
  assert.equal(p.store.size, 0, "no ID made without a page view");
  const out = page({ nav: { globalPrivacyControl: true } });
  await out.fetch(COLLECT);
  assert.equal(out.fetched[0].url, COLLECT, "sent unchanged");
});

test("the ID is replaced after 90 days", () => {
  const a = page();
  a.send(COLLECT);
  const b = page({ store: a.store, now: Date.now() + 91 * DAY });
  b.send(COLLECT);
  assert.notEqual(uidOf(b.opened[0]), uidOf(a.opened[0]));
});

test("only the /collect page view gets it, not /cache or other requests", () => {
  const p = page();
  p.send("https://app.analite.dev/cache?sid=commonshell-dp");
  p.send("https://example.com/collect?x=1");
  assert.deepEqual(p.opened, ["https://app.analite.dev/cache?sid=commonshell-dp", "https://example.com/collect?x=1"]);
  assert.equal(p.store.size, 0, "no ID made without a page view");
});

test("Global Privacy Control or Do Not Track: no ID, kept one deleted, page view still sent", () => {
  for (const nav of [{ globalPrivacyControl: true }, { doNotTrack: "1" }]) {
    const store = new Map([["cs.site.uid", "a".repeat(32) + "." + Date.now()]]);
    const p = page({ store, nav });
    p.send(COLLECT);
    assert.equal(p.opened[0], COLLECT, "sent unchanged");
    assert.equal(store.has("cs.site.uid"), false, "old ID removed");
  }
});

test("blocked storage: page view sent without a uid", () => {
  const p = page({ storageThrows: true });
  p.send(COLLECT);
  assert.equal(p.opened[0], COLLECT);
});

test("a download click says where its page view came from: referrer and campaign tags", async () => {
  const p = page();
  const click = COLLECT.replace("&ht=1", "&e=download_click&ep=%7B%7D");
  await p.fetch(click);
  assert.equal(new URL(p.fetched[0].url).searchParams.has("us"), false, "nothing to copy before the page view");
  await p.fetch(COLLECT.replace("&r=&", "&r=https%3A%2F%2Fwww.linkedin.com%2F&") + "&us=linkedin&um=social&uc=a%20b%26c&uco=x");
  await p.fetch(click);
  const q = new URL(p.fetched[2].url).searchParams;
  assert.deepEqual(
    ["r", "us", "um", "uc", "ut", "uco", "e"].map((k) => q.getAll(k)),
    [["https://www.linkedin.com/"], ["linkedin"], ["social"], ["a b&c"], [], ["x"], ["download_click"]],
  );
  await p.fetch(COLLECT);
  assert.equal(new URL(p.fetched[3].url).searchParams.has("us"), false, "page views are never given another's tags");
});

test("a click by someone who opted out still says where it came from, without an ID", async () => {
  const p = page({ nav: { globalPrivacyControl: true } });
  await p.fetch(COLLECT + "&us=linkedin");
  await p.fetch(COLLECT + "&e=download_click");
  const q = new URL(p.fetched[1].url).searchParams;
  assert.equal(q.get("us"), "linkedin");
  assert.equal(q.has("uid"), false);
});

test("sets no cookie", () => {
  assert.doesNotMatch(SRC, /document\.cookie/);
});
