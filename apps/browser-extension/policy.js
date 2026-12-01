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

// CDP an agent may send. No Target.*, Browser.*, Storage.*, Fetch.*, and no
// Network.* beyond enable/disable, so no cookies or response bodies.
const DOMAINS = ["Page", "Runtime", "DOM", "Input", "Emulation", "Log", "Overlay", "CSS"];
const METHODS = ["Network.enable", "Network.disable", "Accessibility.getFullAXTree"];

export function isAllowedCdpMethod(method) {
  const m = /^([A-Za-z]+)\.[A-Za-z]+$/.exec(typeof method === "string" ? method : "");
  return !!m && (DOMAINS.includes(m[1]) || METHODS.includes(method));
}

// Who the agent says it is, shown on the Allow page: optional, up to 80 characters.
export function checkFrom(from) {
  if (from === undefined || from === null) return null;
  return typeof from === "string" && from.trim() !== "" && from.length <= 80 ? null : "from must be 1 to 80 characters";
}

// Allowed sites, from the popup's text: "example.com, *.dev.site" → ["example.com", "dev.site"].
// A pasted URL counts as its host. Each covers its subdomains.
export function parseDomains(text) {
  const out = [];
  for (let d of String(text ?? "").split(/[\s,]+/)) {
    d = d.trim().toLowerCase().replace(/^\*\./, "");
    if (!d) continue;
    try { if (d.includes("/") || d.includes(":")) d = new URL(d.includes("://") ? d : `https://${d}`).hostname; } catch { continue; }
    d = d.replace(/^\.+|\.+$/g, "");
    if (/^[a-z0-9.-]+$/.test(d) && !out.includes(d)) out.push(d);
  }
  return out;
}

// May the tab show `url`? about:blank always. Without full access only http,
// https and file; with a list of sites, only http(s) pages on them.
export function isAllowedPage(url, { fullAccess = false, domains = [] } = {}) {
  if (url === "about:blank") return true;
  if (!fullAccess && !isAllowedTabUrl(url)) return false;
  if (!domains.length) return typeof url === "string" && url !== "";
  let u;
  try { u = new URL(url); } catch { return false; }
  if (u.protocol !== "http:" && u.protocol !== "https:") return false;
  const host = u.hostname.toLowerCase();
  return domains.some((d) => host === d || host.endsWith("." + d));
}

// May an agent send this DevTools command?
export function isAllowedCommand(method, { fullAccess = false } = {}) {
  return fullAccess ? typeof method === "string" && /^[A-Za-z]+\.[A-Za-z]+$/.test(method) : isAllowedCdpMethod(method);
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
