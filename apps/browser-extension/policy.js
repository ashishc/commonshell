// What the extension accepts. Shared by the service worker and connect.html,
// and imported by tests/policy.test.mjs. No chrome.* calls in here.

export const PROTOCOL_VERSION = 1;

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

// The relay must be ws://127.0.0.1:<port>/ext/<uuid> or ws://[::1]:<port>/ext/<uuid>,
// with nothing else in the URL. Returns an error string, or null if fine.
export function checkRelay(relay) {
  if (typeof relay !== "string" || relay === "") return "no relay address was given";
  let u;
  try { u = new URL(relay); } catch { return "the relay address is not a URL"; }
  if (u.protocol !== "ws:") return "the relay must use ws:";
  if (u.hostname !== "127.0.0.1" && u.hostname !== "[::1]") return `the relay must be on this computer (127.0.0.1 or [::1]), not ${u.hostname}`;
  if (!u.port) return "the relay must name a port";
  if (u.username || u.password) return "the relay address must not carry credentials";
  if (u.search || u.hash) return "the relay address must not have a query or fragment";
  const m = /^\/ext\/([^/]+)$/.exec(u.pathname);
  if (!m || !UUID.test(m[1])) return "the relay path must be /ext/<uuid>";
  return null;
}

export function checkNonce(nonce) {
  if (typeof nonce !== "string" || !/^[A-Za-z0-9_-]{16,128}$/.test(nonce)) return "the nonce must be 16 to 128 letters, digits, - or _";
  return null;
}

export function checkRunName(name) {
  if (typeof name !== "string" || name.trim() === "") return "no test name was given";
  if (name.length > 200) return "the test name is too long";
  return null;
}

// Tabs the extension may attach to or stay attached to.
export function isAllowedTabUrl(url) {
  if (typeof url !== "string") return false;
  if (url === "about:blank") return true;
  let u;
  try { u = new URL(url); } catch { return false; }
  return u.protocol === "http:" || u.protocol === "https:" || u.protocol === "file:";
}

// URLs the runner may navigate to (navigate action and cdp Page.navigate).
export const isAllowedNavigateUrl = isAllowedTabUrl;

const ALLOWED_DOMAINS = ["Page", "Runtime", "DOM", "Input", "Emulation", "Log", "Overlay", "CSS"];
const ALLOWED_METHODS = new Set(["Network.enable", "Network.disable", "Accessibility.getFullAXTree"]);

export function isAllowedCdpMethod(method) {
  if (typeof method !== "string") return false;
  const m = /^([A-Za-z]+)\.([A-Za-z]+)$/.exec(method);
  if (!m) return false;
  return ALLOWED_DOMAINS.includes(m[1]) || ALLOWED_METHODS.has(method);
}
