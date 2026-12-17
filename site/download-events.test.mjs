// Tests for download-events.js: a click on a commonshell.com download link sends the
// Analite custom event download_click with platform mac / windows / linux, carrying the
// anonymous uid from analite-uid.js; nothing under Global Privacy Control / Do Not Track.
// Run: node --test site/download-events.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { webcrypto } from "node:crypto";
import vm from "node:vm";

const SRC = readFileSync(new URL("./download-events.js", import.meta.url), "utf8");
const UID_SRC = readFileSync(new URL("./analite-uid.js", import.meta.url), "utf8");
const HTML = readFileSync(new URL("./index.html", import.meta.url), "utf8");

/** A link (or a child of one) as e.target: closest() finds the a[data-download]. */
function link(platform) {
  const a = { getAttribute: (k) => (k === "data-download" ? platform : null) };
  a.closest = (sel) => (sel === "a[data-download]" && platform !== undefined ? a : null);
  return a;
}

/**
 * A fake page: runs download-events.js with a window.analite whose trackEvent records
 * its calls (or, with realTracker, sends tracker.js's /collect XHR through analite-uid.js).
 */
function page({ nav = {}, analite, realTracker = false } = {}) {
  const listeners = {};
  const document = { addEventListener: (type, fn, capture) => { listeners[type] = { fn, capture }; } };
  const calls = [];
  const opened = [];
  class XMLHttpRequest {
    open(method, url) { opened.push(url); }
    send() {}
  }
  const store = new Map();
  const localStorage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
  };
  const window = { navigator: nav, localStorage, crypto: webcrypto, XMLHttpRequest };
  window.analite = analite !== undefined ? analite : {
    trackEvent: realTracker
      ? (name, opts) => {
          // tracker.js's event request (functions E, U and P in app.analite.dev/tracker.js).
          const q = { p: "/", h: "https://commonshell.com", r: "", sid: "commonshell-dp", e: name, pf: "web", ep: JSON.stringify(opts.props) };
          const qs = Object.keys(q).map((k) => encodeURIComponent(k) + "=" + encodeURIComponent(q[k])).join("&");
          const x = new window.XMLHttpRequest();
          x.open("GET", "https://app.analite.dev/collect?" + qs, true);
          x.send();
        }
      : (name, opts) => calls.push(JSON.parse(JSON.stringify([name, opts]))), // plain objects from the vm realm
  };
  const ctx = { window, document, Date, Uint8Array, Number };
  if (realTracker) vm.runInNewContext(UID_SRC, ctx);
  vm.runInNewContext(SRC, ctx);
  const fire = (type, target, extra = {}) => {
    let prevented = false;
    listeners[type].fn({ type, target, button: 0, preventDefault: () => { prevented = true; }, ...extra });
    return prevented;
  };
  return { listeners, calls, opened, fire, store };
}

test("each platform's click sends download_click with that platform", () => {
  for (const platform of ["mac", "windows", "linux"]) {
    const p = page();
    p.fire("click", link(platform));
    assert.deepEqual(p.calls, [["download_click", { props: { platform } }]]);
  }
});

test("listens in the capture phase, so a page handler can't hide the click", () => {
  const p = page();
  assert.equal(p.listeners.click.capture, true);
  assert.equal(p.listeners.auxclick.capture, true);
});

test("middle-click (opens in a new tab) counts; right-click does not", () => {
  const p = page();
  p.fire("auxclick", link("mac"), { button: 1 });
  p.fire("auxclick", link("mac"), { button: 2 });
  assert.deepEqual(p.calls, [["download_click", { props: { platform: "mac" } }]]);
});

test("other links and unknown platforms send nothing", () => {
  const p = page();
  p.fire("click", link(undefined));
  p.fire("click", link("android"));
  p.fire("click", link("hasOwnProperty"));
  p.fire("click", null);
  assert.deepEqual(p.calls, []);
});

test("Global Privacy Control or Do Not Track: nothing sent", () => {
  for (const nav of [{ globalPrivacyControl: true }, { doNotTrack: "1" }, { doNotTrack: "yes" }]) {
    const p = page({ nav });
    p.fire("click", link("windows"));
    assert.deepEqual(p.calls, [], JSON.stringify(nav));
  }
});

test("the download is never stopped, even when the tracker is missing or throws", () => {
  for (const analite of [null, {}, { trackEvent: () => { throw new Error("boom"); } }]) {
    const p = page({ analite });
    assert.equal(p.fire("click", link("mac")), false);
  }
});

test("the /collect request is an Analite event with platform and the anonymous uid", () => {
  const p = page({ realTracker: true });
  p.fire("click", link("linux"));
  assert.equal(p.opened.length, 1);
  const u = new URL(p.opened[0]);
  assert.equal(u.searchParams.get("sid"), "commonshell-dp");
  assert.equal(u.searchParams.get("e"), "download_click");
  assert.deepEqual(JSON.parse(u.searchParams.get("ep")), { platform: "linux" });
  assert.match(u.searchParams.get("uid"), /^[0-9a-f]{32}$/);
});

test("sets no cookie", () => {
  assert.doesNotMatch(SRC, /document\.cookie/);
});

test("index.html: every download link names its platform, and the script loads after the tracker", () => {
  const links = [...HTML.matchAll(/<a [^>]*href="(https:\/\/dl\.commonshell\.com\/[^"]+|[^"]*#install-linux)"[^>]*>/g)];
  assert.ok(links.length >= 7, `found ${links.length} download links`);
  for (const [tag, href] of links) {
    const want = href.includes("/mac/") ? "mac" : href.includes("/windows/") ? "windows" : "linux";
    assert.ok(tag.includes(`data-download="${want}"`), `${tag} needs data-download="${want}"`);
  }
  const tracker = HTML.indexOf('<script id="analite-script"');
  const events = HTML.indexOf('<script defer src="/download-events.js"></script>');
  assert.ok(events > tracker && tracker > 0, "download-events.js loads once, after tracker.js");
  assert.equal(HTML.split("/download-events.js").length, 2);
});
