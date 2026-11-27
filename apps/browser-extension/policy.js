// What the extension accepts. Pure functions, tested by tests/policy.test.mjs.

export function checkNonce(nonce) {
  return typeof nonce === "string" && /^[A-Za-z0-9_-]{16,128}$/.test(nonce) ? null : "the nonce must be 16 to 128 letters, digits, - or _";
}

export function checkRunName(name) {
  if (typeof name !== "string" || name.trim() === "") return "no test name was given";
  return name.length > 200 ? "the test name is too long" : null;
}

// Pages a test may use: http, https, file and exactly about:blank.
export function isAllowedTabUrl(url) {
  if (url === "about:blank") return true;
  try {
    return ["http:", "https:", "file:"].includes(new URL(url).protocol);
  } catch {
    return false;
  }
}

// CDP the Mac may send. No Target.*, Browser.*, Storage.*, Fetch.*, and no
// Network.* beyond enable/disable, so no cookies or response bodies.
const DOMAINS = ["Page", "Runtime", "DOM", "Input", "Emulation", "Log", "Overlay", "CSS"];
const METHODS = ["Network.enable", "Network.disable", "Accessibility.getFullAXTree"];

export function isAllowedCdpMethod(method) {
  const m = /^([A-Za-z]+)\.[A-Za-z]+$/.exec(typeof method === "string" ? method : "");
  return !!m && (DOMAINS.includes(m[1]) || METHODS.includes(method));
}

// A pairing code (cs1.<base64url>), or a link with one after #pair=. Returns the code or null.
export function parsePairCode(text) {
  if (typeof text !== "string") return null;
  const code = text.trim().split("#pair=").pop();
  return /^(cs1|pf1)\.[A-Za-z0-9_-]{20,4096}={0,2}$/.test(code) ? code : null;
}

// Your own relay's URL: https, or plain http on this computer (iroh-relay --dev).
// Returns null when it's fine, else why not.
export function checkRelayUrl(text) {
  let u;
  try { u = new URL(String(text ?? "").trim()); } catch { return "that isn't a URL (e.g. https://relay.example.com)"; }
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(u.hostname);
  if (u.protocol === "https:" || (u.protocol === "http:" && local)) return null;
  return "the relay must use https:// (plain http only for one on this computer)";
}
