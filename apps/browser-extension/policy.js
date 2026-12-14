// What the extension accepts. Pure functions, tested by tests/policy.test.mjs.

export function checkNonce(nonce) {
  return typeof nonce === "string" && /^[A-Za-z0-9_-]{16,128}$/.test(nonce) ? null : "the nonce must be 16 to 128 letters, digits, - or _";
}

export function checkRunName(name) {
  if (typeof name !== "string" || name.trim() === "") return "no test name was given";
  return name.length > 200 ? "the test name is too long" : null;
}

// Who the agent says it is, shown in the popup: optional, up to 80 characters.
export function checkFrom(from) {
  if (from === undefined || from === null) return null;
  return typeof from === "string" && from.trim() !== "" && from.length <= 80 ? null : "from must be 1 to 80 characters";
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

// The agent's check URL (whoami): only http://127.0.0.1:<port>/<secret>, so the
// extension never fetches anything else for it.
export function checkHereUrl(url) {
  return typeof url === "string" && /^http:\/\/127\.0\.0\.1:\d{2,5}\/[A-Za-z0-9_-]{16,128}$/.test(url) ? null : "not a local check URL";
}

// The IP addresses an agent reports (whoami): up to 8 IPv4 or IPv6 addresses.
export function checkIps(ips) {
  const ok = (ip) => typeof ip === "string" && ip.length <= 45 && (/^(\d{1,3}\.){3}\d{1,3}$/.test(ip) || (/^[0-9a-fA-F:]+$/.test(ip) && ip.includes(":")));
  return Array.isArray(ips) && ips.length <= 8 && ips.every(ok) ? null : "ips must be up to 8 IP addresses";
}

// The agent's computer name (whoami): up to 80 characters.
export function checkMachine(name) {
  return typeof name === "string" && name.trim() !== "" && name.length <= 80 ? null : "the machine name must be 1 to 80 characters";
}
