// Automated version of tests/manual.md. Each case gets its own throwaway
// Chrome (temporary profile) with the extension loaded unpacked, its own
// chromedriver session and its own relay.
//
//   node e2e.mjs [case ...]      (no names: all cases)
//
// Env: CS_CHROMEDRIVER (path), CS_CHROME (path), CS_HEADED=1 to watch.

import path from "node:path";
import { fileURLToPath } from "node:url";
import { launchChrome, startChromedriver, WebDriver, sleep } from "./chrome.mjs";
import { Relay, standardChecks } from "./relay.mjs";

const EXT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CHROMEDRIVER = process.env.CS_CHROMEDRIVER;
if (!CHROMEDRIVER) { console.error("set CS_CHROMEDRIVER"); process.exit(2); }

function assert(cond, msg) { if (!cond) throw new Error("assertion failed: " + msg); }
const log = (...a) => console.log("   ", ...a);

// ---------------------------------------------------------------- helpers

// Open connect.html for `relay` in a new tab. Returns the tab's handle.
async function openConnect(env, relay, run, opts) {
  const { d } = env;
  const live = await d.handles();
  if (!live.includes(await d.cmd("GET", "/window").catch(() => null))) await d.switchTo(live[0]);
  const nt = await d.newTab();
  if (!nt?.handle) throw new Error("new tab: " + JSON.stringify(nt) + " handles " + JSON.stringify(live));
  const h = nt.handle;
  await d.switchTo(h);
  await d.navigate(relay.connectUrl(run, opts));
  return h;
}

// Approve the request on the current connect page. `pick` is "new" or a
// predicate on the listed tab URL.
async function allow(env, pick) {
  const { d } = env;
  await d.waitFor(() => d.exec("return !document.getElementById('ask').hidden"), 5000, "approval form");
  const value = await d.exec(`
    const want = arguments[0];
    const items = [...document.querySelectorAll('input[name="tab"]')].map(i => ({ v: i.value, url: i.closest('label').querySelector('.muted').textContent }));
    const hit = want === "new" ? items.find(i => i.v === "new") : items.find(i => i.v !== "new" && i.url.startsWith(want));
    return hit ? hit.v : null;`, [pick]);
  assert(value, `tab ${pick} is offered`);
  await d.click(await d.find(`#tab-${value}`));
  await d.waitFor(() => d.exec("return !document.getElementById('allow').disabled"), 3000, "Allow enabled");
  const connectTab = await d.cmd("GET", "/window");
  await d.click(await d.find("#allow"));
  // On success the extension closes the connect tab; wait for that, then
  // stand WebDriver on a live tab.
  await d.waitFor(async () => !(await d.handles()).includes(connectTab), 5000, "connect tab to close");
  await d.switchTo((await d.handles())[0]);
}

// Read extension state from an extension page: badge, our tab groups, popup text.
async function extState(env) {
  const { d, chrome } = env;
  let back = await d.cmd("GET", "/window").catch(() => null);
  if (!back || !(await d.handles()).includes(back)) { back = (await d.handles())[0]; await d.switchTo(back); }
  const h = (await d.newTab()).handle;
  await d.switchTo(h);
  await d.navigate(`chrome-extension://${chrome.extId}/popup.html`);
  await sleep(300);
  const st = await d.execAsync(`
    const done = arguments[arguments.length - 1];
    (async () => {
      const groups = await chrome.tabGroups.query({ title: "Commonshell test" });
      const tabs = groups.length ? await chrome.tabs.query({ groupId: groups[0].id }) : [];
      done({ badge: await chrome.action.getBadgeText({}), groups: groups.map(g => ({ color: g.color, title: g.title })),
             groupTabs: tabs.map(t => t.id), popup: document.body.innerText });
    })();`);
  await d.closeWindow();
  await d.switchTo(back).catch(async () => { const hs = await d.handles(); await d.switchTo(hs[0]); });
  return st;
}

// Start a run on the fixture tab and return the session after hello.
async function startRun(env, run = "E2E run") {
  const { d, relay } = env;
  await d.navigate(relay.fixtureUrl);
  await openConnect(env, relay, run);
  await allow(env, relay.fixtureUrl);
  const s = await relay.nextSession();
  const hello = await s.waitFor((f) => f.type === "hello", 5000, "hello");
  assert(s.frames[0] === hello, "hello is the first frame");
  assert(hello.version === 1 && hello.nonce === relay.nonce && Number.isInteger(hello.tab) && hello.url === relay.fixtureUrl, "hello fields: " + JSON.stringify(hello));
  assert(s.origin === `chrome-extension://${env.chrome.extId}`, "Origin is the extension");
  log("hello", JSON.stringify(hello));
  return { s, hello };
}

// ------------------------------------------------------------------ cases

const cases = {
  async allow(env) {
    const { s, hello } = await startRun(env);
    await standardChecks(s, log);

    const info = await s.call("info");
    assert(info.ok && info.value.tab === hello.tab && info.value.url === env.relay.fixtureUrl && typeof info.value.title === "string", "info: " + JSON.stringify(info));
    log("info ->", JSON.stringify(info.value));

    const shot = await s.call("screenshot");
    assert(shot.ok && shot.value.format === "png" && Buffer.from(shot.value.data, "base64").subarray(1, 4).toString() === "PNG", "screenshot is a PNG");
    log(`screenshot -> png, ${shot.value.data.length} base64 chars`);

    await s.cdp("Page.enable");
    const nav = await s.call("navigate", { url: env.relay.fixtureUrl + "?again" });
    assert(nav.ok, "navigate http: " + JSON.stringify(nav));
    const ev = await s.waitFor((f) => f.type === "cdp_event" && f.method === "Page.loadEventFired", 5000, "Page.loadEventFired");
    log("navigate ok; cdp_event", ev.method);
    const blank = await s.call("navigate", { url: "about:blank" });
    assert(blank.ok, "navigate about:blank");

    const st = await extState(env);
    log("while running:", JSON.stringify({ badge: st.badge, groups: st.groups, groupTabs: st.groupTabs }));
    assert(st.badge === "TEST", "badge shows TEST");
    assert(st.groups.length === 1 && st.groups[0].color === "purple" && st.groupTabs.includes(hello.tab), "tab is in the Commonshell test group");
    assert(st.popup.includes("E2E run") && st.popup.includes("Stop"), "popup shows the run and Stop: " + st.popup);

    const det = await s.call("detach");
    assert(det.ok, "detach ok");
    await s.waitClosed(5000);
    log("detach -> ok, socket closed");
    await sleep(300);
    const after = await extState(env);
    assert(after.badge === "" && after.groups.length === 0 && after.popup.includes("No test is running"), "cleaned up after detach: " + JSON.stringify(after));
    const handles = await env.d.handles();
    let tabKept = false;
    for (const h of handles) { await env.d.switchTo(h); if ((await env.d.currentUrl()) === "about:blank") tabKept = true; }
    assert(tabKept, "approved tab stays open after detach");
    log("after detach: badge cleared, group gone, tab kept");
  },

  async deny(env) {
    const { d, relay } = env;
    await d.navigate(relay.fixtureUrl);
    await openConnect(env, relay, "Denied run");
    await d.waitFor(() => d.exec("return !document.getElementById('ask').hidden"), 5000, "approval form");
    await d.click(await d.find("#deny"));
    const s = await relay.nextSession(5000);
    const f = await s.waitFor(() => true, 5000, "a frame");
    assert(f.type === "denied" && f.nonce === relay.nonce && f.version === 1, "first frame is denied: " + JSON.stringify(f));
    await s.waitClosed(5000);
    assert(!s.frames.some((x) => x.type === "hello"), "no hello after deny");
    log("denied frame", JSON.stringify(f), "then socket closed");
    const text = await d.exec("return document.body.innerText");
    assert(text.includes("Denied"), "page says Denied");
    const st = await extState(env);
    assert(st.badge === "" && st.groups.length === 0, "nothing attached: " + JSON.stringify(st));
    log("no badge, no tab group");
  },

  async non_loopback(env) {
    const { d, relay } = env;
    const u = relay.uuid;
    const bad = [
      `ws://192.168.1.5:${relay.port}/ext/${u}`,
      `ws://example.com:${relay.port}/ext/${u}`,
      `ws://localhost:${relay.port}/ext/${u}`,
      `ws://0.0.0.0:${relay.port}/ext/${u}`,
      `wss://127.0.0.1:${relay.port}/ext/${u}`,
      `ws://127.0.0.1:${relay.port}/other`,
      `ws://127.0.0.1:${relay.port}/ext/not-a-uuid`,
      `ws://127.0.0.1:${relay.port}/ext/${u}?x=1`,
      `ws://user:pw@127.0.0.1:${relay.port}/ext/${u}`,
    ];
    await openConnect(env, relay, "x", { relay: bad[0] });
    for (const r of bad) {
      await d.navigate(relay.connectUrl("Bad relay", { relay: r }));
      const st = await d.waitFor(() => d.exec(`
        const v = id => !document.getElementById(id).hidden;
        return (v('refused') || v('ask')) && { refused: v('refused'), ask: v('ask'), text: document.getElementById('refused-reason').textContent };`), 5000, "page state");
      assert(st.refused && !st.ask, `refused ${r}`);
      log(`${r} -> ${st.text}`);
    }
    const good = relay.connectUrl("Bad nonce", { nonce: "short" });
    await d.navigate(good);
    await sleep(300);
    assert(await d.exec("return !document.getElementById('refused').hidden"), "short nonce refused");
    await sleep(500);
    assert(relay.upgrades === 0, "relay saw no connection attempt");
    log("relay saw 0 connection attempts");
  },

  async forbidden_cdp(env) {
    const { s } = await startRun(env);
    for (const m of ["Storage.clearDataForOrigin", "Target.getTargets", "Target.createTarget", "Browser.getVersion", "Browser.close",
      "Network.getAllCookies", "Network.getCookies", "Network.setCookie", "Network.setCookies", "SystemInfo.getInfo", "Network.clearBrowserCookies", "Fetch.enable", "Page", ""]) {
      const r = await s.cdp(m);
      assert(r.ok === false && r.error === `not allowed: ${m}`, `${m} refused: ${JSON.stringify(r)}`);
      log(`${m || "(empty)"} -> ${r.error}`);
    }
    for (const m of ["Network.enable", "Network.disable", "DOM.getDocument", "Accessibility.getFullAXTree", "CSS.enable", "Log.enable", "Emulation.setFocusEmulationEnabled"]) {
      const params = m === "Emulation.setFocusEmulationEnabled" ? { enabled: true } : {};
      if (m === "CSS.enable") await s.cdp("DOM.enable");
      const r = await s.cdp(m, params);
      assert(r.ok, `${m} allowed: ${JSON.stringify(r).slice(0, 200)}`);
    }
    log("allowed methods (Network.enable/disable, DOM, Accessibility.getFullAXTree, CSS, Log, Emulation) -> ok");
    const u = await s.call("bogus");
    assert(!u.ok && u.error === "unknown action: bogus", "unknown action refused");
    await s.call("detach");
  },

  async popup_stop(env) {
    const { s } = await startRun(env, "Popup run");
    const { d, chrome } = env;
    const h = (await d.newTab()).handle;
    await d.switchTo(h);
    await d.navigate(`chrome-extension://${chrome.extId}/popup.html`);
    await d.waitFor(() => d.exec("return !document.getElementById('active').hidden"), 5000, "popup shows the run");
    const text = await d.exec("return document.body.innerText");
    assert(text.includes('"Popup run"') && text.includes("CS fixture"), "popup text: " + text);
    await d.click(await d.find("#stop"));
    const f = await s.waitFor((x) => x.type === "detached", 5000, "detached");
    assert(f.reason === "stopped_by_user", "reason stopped_by_user: " + JSON.stringify(f));
    await s.waitClosed(5000);
    await d.waitFor(() => d.exec("return !document.getElementById('idle').hidden"), 5000, "popup shows idle");
    log("popup Stop ->", JSON.stringify(f), "then socket closed; popup now idle");
    await d.switchToUrl((u) => u === env.relay.fixtureUrl);
    log("approved tab still open");
  },

  async tab_closed(env) {
    const { s } = await startRun(env);
    // Keep another tab open so closing this one doesn't end the WebDriver session.
    const spare = (await env.d.newTab()).handle;
    await env.d.switchToUrl((u) => u === env.relay.fixtureUrl);
    await env.d.closeWindow();
    await env.d.switchTo(spare);
    const f = await s.waitFor((x) => x.type === "detached", 5000, "detached");
    assert(f.reason === "tab_closed", "reason tab_closed: " + JSON.stringify(f));
    await s.waitClosed(5000);
    log("closed the tab ->", JSON.stringify(f), "then socket closed");
    const st = await extState(env);
    assert(st.badge === "", "badge cleared");
  },

  async forbidden_url(env) {
    const { s, hello } = await startRun(env);
    for (const url of ["chrome://settings", "chrome-extension://" + env.chrome.extId + "/popup.html", "javascript:alert(1)", "devtools://devtools/bundled/inspector.html", "data:text/html,hi"]) {
      const a = await s.cdp("Page.navigate", { url });
      assert(!a.ok && a.error === `not allowed url: ${url}`, "cdp Page.navigate refused: " + JSON.stringify(a));
      const b = await s.call("navigate", { url });
      assert(!b.ok && b.error === `not allowed url: ${url}`, "navigate refused: " + JSON.stringify(b));
      log(`${url} -> refused by cdp Page.navigate and navigate`);
    }
    const info = await s.call("info");
    assert(info.ok && info.value.url === env.relay.fixtureUrl, "tab did not move");
    // The person (here WebDriver) sends the tab to chrome://settings.
    await env.d.switchToUrl((u) => u === env.relay.fixtureUrl);
    await env.d.navigate("chrome://settings").catch(() => {});
    const f = await s.waitFor((x) => x.type === "detached", 8000, "detached");
    assert(f.reason === "forbidden_url", "reason forbidden_url: " + JSON.stringify(f));
    await s.waitClosed(5000);
    log("tab went to chrome://settings ->", JSON.stringify(f), "then socket closed");
    assert(hello.tab, "");
  },

  async one_at_a_time(env) {
    const { s: first } = await startRun(env, "First run");
    const relay2 = await Relay.start({ extId: env.chrome.extId });
    env.cleanup.push(() => relay2.close());
    await openConnect(env, relay2, "Second run");
    const d = env.d;
    await d.waitFor(() => d.exec("return !document.getElementById('busy').hidden"), 5000, "busy notice");
    const text = await d.exec("return document.getElementById('busy').innerText");
    assert(text.includes("already running") && text.includes("First run"), "busy text: " + text);
    log("second connect page ->", JSON.stringify(text.split("\n")[0]));
    await d.click(await d.find("#busy-stop"));
    const f = await first.waitFor((x) => x.type === "detached", 5000, "first run detached");
    assert(f.reason === "stopped_by_user", "first run stopped: " + JSON.stringify(f));
    await first.waitClosed(5000);
    log("Stop that test -> first run got", JSON.stringify(f));
    await allow(env, "new");
    const s2 = await relay2.nextSession();
    const hello = await s2.waitFor((x) => x.type === "hello", 5000, "second hello");
    assert(hello.nonce === relay2.nonce && hello.url === "about:blank", "second run on a new tab: " + JSON.stringify(hello));
    log("second run approved on a new tab ->", JSON.stringify(hello));
    s2.close();
    await sleep(500);
    const st = await extState(env);
    assert(st.badge === "" && st.groups.length === 0, "runner closing the socket ends the run: " + JSON.stringify(st));
    log("runner closed its socket -> extension cleaned up");
  },
};

// -------------------------------------------------------------------- run

const wanted = process.argv.slice(2);
const names = wanted.length ? wanted : Object.keys(cases);
let failed = 0;
for (const name of names) {
  if (!cases[name]) { console.log(`unknown case ${name}`); failed++; continue; }
  const env = { cleanup: [] };
  let chrome, driver, relay;
  const t0 = Date.now();
  try {
    chrome = env.chrome = await launchChrome({ extensionDir: EXT_DIR, headless: process.env.CS_HEADED !== "1" });
    driver = await startChromedriver(CHROMEDRIVER);
    relay = env.relay = await Relay.start({ extId: chrome.extId });
    env.d = await WebDriver.attach(driver.url, chrome.debuggerAddress);
    console.log(`-- ${name}`);
    await cases[name](env);
    console.log(`PASS ${name} (${((Date.now() - t0) / 1000).toFixed(1)}s)`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}: ${e.message}`);
  } finally {
    for (const f of env.cleanup) await f();
    relay?.close();
    await env.d?.quit();
    driver?.kill();
    await chrome?.close();
  }
}
console.log(failed ? `${failed} of ${names.length} failed` : `all ${names.length} passed`);
process.exit(failed ? 1 : 0);
