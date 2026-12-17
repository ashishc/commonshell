// Tests for analite-downloads.js: a click on a Mac, Windows or Linux download link on commonshell.com
// sends the Analite event download_click with {platform, place}, through tracker.js's
// trackEvent (the /collect request), so analite-uid.js puts the anonymous uid on it; no uid
// under Global Privacy Control / Do Not Track, no cookie.
// Run: node --test site/analite-downloads.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { webcrypto } from "node:crypto";
import vm from "node:vm";

const SRC = readFileSync(new URL("./analite-downloads.js", import.meta.url), "utf8");
const UID = readFileSync(new URL("./analite-uid.js", import.meta.url), "utf8");
const INDEX = readFileSync(new URL("./index.html", import.meta.url), "utf8");
const MAC = "https://dl.commonshell.com/mac/Commonshell_0.1.4_universal.dmg";
const WIN = "https://dl.commonshell.com/windows/Commonshell_0.1.4_x64-setup.exe";
const LINUX = "https://github.com/ashishc/commonshell/blob/main/docs/reference.md#install-linux";

/** A minimal element: tag, attributes, parent; closest() understands the selectors the script uses. */
function el(tag, attrs = {}, parent = null) {
  const e = { tagName: tag.toUpperCase(), id: attrs.id || "", href: attrs.href, parentElement: parent };
  const matches = (sel) => sel.split(",").some((s) => {
    const m = /^\s*(\w+)?(?:\[(\w+)\])?\s*$/.exec(s);
    return (!m[1] || e.tagName === m[1].toUpperCase()) && (!m[2] || (m[2] === "id" ? e.id !== "" : e[m[2]] !== undefined));
  });
  e.closest = (sel) => { for (let n = e; n; n = n.parentElement) if (n.matches(sel)) return n; return null; };
  e.matches = matches;
  return e;
}

/** The home page's layout: hero in <main id=main>, #install, #download (with #final-actions). */
function layout() {
  const main = el("main", { id: "main" });
  const hero = el("div", {}, el("div", {}, main));
  const install = el("div", {}, el("section", { id: "install" }, main));
  const final = el("div", { id: "final-actions" }, el("section", { id: "download" }, main));
  return {
    heroMac: el("a", { href: MAC }, hero),
    heroWin: el("a", { href: WIN }, hero),
    installWin: el("a", { href: WIN }, install),
    finalMac: el("a", { href: MAC }, final),
    finalWin: el("a", { href: WIN }, final),
    heroLinux: el("a", { href: LINUX }, hero),
    installLinux: el("a", { href: LINUX }, install),
    otherDoc: el("a", { href: "https://github.com/ashishc/commonshell/blob/main/docs/reference.md" }, install),
    howLink: el("a", { href: "https://commonshell.com/#how" }, hero),
    research: el("a", { href: "https://commonshell.com/research/" }, final),
    linuxDoc: el("a", { href: "https://dl.commonshell.com/linux/x.AppImage" }, install),
  };
}

/**
 * A fake page running analite-uid.js and analite-downloads.js. window.analite.trackEvent
 * builds the /collect URL the way tracker.js 's trackEvent does (p, h, r, sid, e, pf, ep)
 * and opens it with XMLHttpRequest, so analite-uid.js sees it like the real one.
 */
function page({ nav = {}, tracker = true, throws = false } = {}) {
  const opened = [], listeners = {};
  class XMLHttpRequest { open(method, url) { opened.push(url); } }
  const store = new Map();
  const localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) };
  const document = { cookie: "", addEventListener: (t, f) => (listeners[t] ||= []).push(f) };
  const window = { navigator: nav, localStorage, crypto: webcrypto, XMLHttpRequest, document };
  const ctx = { window, document, Date, Uint8Array, Number };
  vm.runInNewContext(UID, ctx);
  if (tracker) {
    window.analite = {
      trackPageview() {},
      trackEvent(name, opts = {}) {
        if (throws) throw new Error("You must call Analite.initialize() before calling Analite.trackEvent().");
        const q = { p: "/", h: "https://commonshell.com", r: "", sid: "commonshell-dp", e: name, pf: "web" };
        if (opts.props) q.ep = JSON.stringify(opts.props);
        const url = "https://app.analite.dev/collect?" + new URLSearchParams(q);
        new window.XMLHttpRequest().open("GET", url, true);
      },
    };
  }
  vm.runInNewContext(SRC, ctx);
  const fire = (type, target, button = 0) => (listeners[type] || []).forEach((f) => f({ type, target, button }));
  return { opened, fire, document, store };
}

const parsed = (url) => {
  const q = new URL(url).searchParams;
  return { e: q.get("e"), sid: q.get("sid"), ep: q.get("ep") && JSON.parse(q.get("ep")), uid: q.get("uid") };
};

test("each Mac / Windows / Linux download link sends download_click with platform and place, plus a uid", () => {
  const l = layout();
  const cases = [
    [l.heroMac, "mac", "hero"], [l.heroWin, "windows", "hero"], [l.installWin, "windows", "install"],
    [l.finalMac, "mac", "final"], [l.finalWin, "windows", "final"],
    [l.heroLinux, "linux", "hero"], [l.installLinux, "linux", "install"],
  ];
  const p = page();
  for (const [a] of cases) p.fire("click", a);
  assert.equal(p.opened.length, cases.length, "one /collect request per click");
  const uids = new Set();
  cases.forEach(([, platform, place], i) => {
    const h = parsed(p.opened[i]);
    assert.equal(h.e, "download_click");
    assert.equal(h.sid, "commonshell-dp");
    assert.deepEqual(h.ep, { platform, place });
    assert.match(h.uid, /^[0-9a-f]{32}$/, "anonymous uid on the event");
    uids.add(h.uid);
  });
  assert.equal(uids.size, 1, "same visitor ID as their page views");
  assert.equal(p.document.cookie, "", "no cookie");
});

test("a click on text inside the link counts (event target is a child)", () => {
  const l = layout();
  const span = el("span", {}, l.heroMac);
  const p = page();
  p.fire("click", span);
  assert.deepEqual(parsed(p.opened[0]).ep, { platform: "mac", place: "hero" });
});

test("middle click counts; right click (auxclick button 2) does not", () => {
  const l = layout();
  const p = page();
  p.fire("auxclick", l.finalWin, 1);
  p.fire("auxclick", l.finalWin, 2);
  assert.equal(p.opened.length, 1);
  assert.deepEqual(parsed(p.opened[0]).ep, { platform: "windows", place: "final" });
});

test("other links and non-links send nothing", () => {
  const l = layout();
  const p = page();
  for (const t of [l.howLink, l.research, l.linuxDoc, l.otherDoc, el("p"), null]) p.fire("click", t);
  assert.deepEqual(p.opened, []);
});

test("Global Privacy Control or Do Not Track: event sent without a uid, nothing stored", () => {
  for (const nav of [{ globalPrivacyControl: true }, { doNotTrack: "1" }]) {
    const p = page({ nav });
    p.fire("click", layout().heroMac);
    const h = parsed(p.opened[0]);
    assert.equal(h.e, "download_click");
    assert.equal(h.uid, null);
    assert.equal(p.store.size, 0);
  }
});

test("tracker not loaded or not initialised: no error, the download is not blocked", () => {
  for (const opts of [{ tracker: false }, { throws: true }]) {
    const p = page(opts);
    assert.doesNotThrow(() => p.fire("click", layout().heroMac));
    assert.deepEqual(p.opened, []);
  }
});

test("index.html loads analite-downloads.js after analite-uid.js, and every download link is mac, windows or the Linux guide", () => {
  assert.equal(INDEX.split('<script defer src="/analite-downloads.js"></script>').length - 1, 1, "loaded once");
  assert.ok(INDEX.indexOf("/analite-uid.js") < INDEX.indexOf("/analite-downloads.js"), "after analite-uid.js");
  const links = [...INDEX.matchAll(/<a [^>]*href="(https:\/\/dl\.commonshell\.com\/[^"]+)"/g)].map((m) => m[1]);
  assert.ok(links.length >= 5, `found ${links.length} download links`);
  for (const h of links) assert.match(h, /^https:\/\/dl\.commonshell\.com\/(mac|windows)\//);
  assert.ok(INDEX.split(`href="${LINUX}"`).length - 1 >= 2, "Linux guide linked from hero and install");
});
