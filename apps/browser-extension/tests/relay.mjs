// A stand-in for the `cs test --target external` runner.
//
// It listens on 127.0.0.1 only (port 0), serves a fixture page over HTTP and
// accepts the extension's WebSocket on /ext/<uuid>. The WebSocket server is a
// minimal RFC 6455 implementation (text frames, fragmentation, ping/pong,
// close), so this needs nothing but Node.
//
// As a library: `const relay = await Relay.start({ extId })`, then
// `relay.connectUrl(run)`, `await relay.nextSession()`, `session.call(...)`.
//
// As a script (manual tests): `node relay.mjs --ext-id <id> [--run name] [--hold]`
// prints the fixture and connect URLs, then runs the standard checks on the
// first session that says hello.

import http from "node:http";
import crypto from "node:crypto";

const GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

export const FIXTURE_HTML = `<!doctype html>
<html><head><meta charset="utf-8"><title>CS fixture</title></head>
<body style="font:16px sans-serif;padding:20px">
<h1 id="h">Not clicked</h1>
<button id="b" style="position:absolute;left:40px;top:120px;width:200px;height:60px"
  onclick="window.clicks=(window.clicks||0)+1;document.getElementById('h').textContent='Clicked '+window.clicks;document.title='CS fixture clicked'">Click me</button>
</body></html>`;

// ------------------------------------------------------------ WebSocket

class WsConn {
  constructor(socket, req) {
    this.socket = socket;
    this.req = req;
    this.buf = Buffer.alloc(0);
    this.frags = [];
    this.closed = false;
    this.closeCode = null;
    this.onmessage = null;
    this.onclose = null;
    socket.on("data", (d) => { this.buf = Buffer.concat([this.buf, d]); this.#parse(); });
    socket.on("close", () => this.#closed());
    socket.on("error", () => this.#closed());
  }

  #parse() {
    for (;;) {
      if (this.buf.length < 2) return;
      const b0 = this.buf[0], b1 = this.buf[1];
      const fin = (b0 & 0x80) !== 0, op = b0 & 0x0f, masked = (b1 & 0x80) !== 0;
      let len = b1 & 0x7f, off = 2;
      if (len === 126) { if (this.buf.length < 4) return; len = this.buf.readUInt16BE(2); off = 4; }
      else if (len === 127) { if (this.buf.length < 10) return; len = Number(this.buf.readBigUInt64BE(2)); off = 10; }
      if (!masked) { this.#fail(1002); return; } // RFC 6455 5.1: client frames are masked
      if (this.buf.length < off + 4 + len) return;
      const mask = this.buf.subarray(off, off + 4);
      const payload = Buffer.from(this.buf.subarray(off + 4, off + 4 + len));
      for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i & 3];
      this.buf = this.buf.subarray(off + 4 + len);
      if (op === 0x8) { this.closeCode = payload.length >= 2 ? payload.readUInt16BE(0) : 1005; this.#sendFrame(0x8, payload.subarray(0, 2)); this.socket.end(); this.#closed(); return; }
      if (op === 0x9) { this.#sendFrame(0xa, payload); continue; }
      if (op === 0xa) continue;
      if (op === 0x1 || op === 0x2 || op === 0x0) {
        this.frags.push(payload);
        if (fin) { const msg = Buffer.concat(this.frags).toString("utf8"); this.frags = []; this.onmessage?.(msg); }
        continue;
      }
      this.#fail(1002);
      return;
    }
  }

  #sendFrame(op, payload) {
    if (this.socket.destroyed) return;
    const len = payload.length;
    let head;
    if (len < 126) head = Buffer.from([0x80 | op, len]);
    else if (len < 65536) { head = Buffer.alloc(4); head[0] = 0x80 | op; head[1] = 126; head.writeUInt16BE(len, 2); }
    else { head = Buffer.alloc(10); head[0] = 0x80 | op; head[1] = 127; head.writeBigUInt64BE(BigInt(len), 2); }
    this.socket.write(Buffer.concat([head, payload]));
  }

  send(text) { if (!this.closed) this.#sendFrame(0x1, Buffer.from(text, "utf8")); }

  close(code = 1000) {
    if (this.closed) return;
    const p = Buffer.alloc(2); p.writeUInt16BE(code, 0);
    this.#sendFrame(0x8, p);
    this.socket.end();
    this.#closed();
  }

  #fail(code) { this.close(code); }

  #closed() {
    if (this.closed) return;
    this.closed = true;
    this.onclose?.();
  }
}

// --------------------------------------------------------------- Session

// One extension connection. Collects every frame; `call` waits for the result.
export class Session {
  constructor(conn, origin) {
    this.conn = conn;
    this.origin = origin;
    this.frames = [];
    this.hello = null;
    this.nextId = 1;
    this.pending = new Map();
    this.waiters = [];
    this.closed = false;
    conn.onmessage = (text) => {
      let msg;
      try { msg = JSON.parse(text); } catch { return; }
      this.frames.push(msg);
      if (msg.type === "result" && this.pending.has(msg.id)) { this.pending.get(msg.id)(msg); this.pending.delete(msg.id); }
      this.#wake();
    };
    conn.onclose = () => { this.closed = true; this.#wake(); for (const [, res] of this.pending) res({ ok: false, error: "socket closed" }); this.pending.clear(); };
  }

  #wake() { const w = this.waiters; this.waiters = []; for (const f of w) f(); }

  // Wait until `pred(frame)` matches some frame (returns it) or the timeout.
  async waitFor(pred, ms = 10_000, what = "frame") {
    const deadline = Date.now() + ms;
    for (;;) {
      const f = this.frames.find(pred);
      if (f) return f;
      if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}; frames: ${JSON.stringify(this.frames.map((x) => x.type + (x.method ? ":" + x.method : "")))}`);
      await new Promise((res) => { this.waiters.push(res); setTimeout(res, 200); });
    }
  }

  async waitClosed(ms = 10_000) {
    const deadline = Date.now() + ms;
    while (!this.closed) {
      if (Date.now() > deadline) throw new Error("timed out waiting for the socket to close");
      await new Promise((res) => { this.waiters.push(res); setTimeout(res, 200); });
    }
  }

  call(action, args = {}, ms = 10_000) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const t = setTimeout(() => { this.pending.delete(id); reject(new Error(`call ${action} timed out`)); }, ms);
      this.pending.set(id, (m) => { clearTimeout(t); resolve(m); });
      this.conn.send(JSON.stringify({ type: "call", id, action, args }));
    });
  }

  cdp(method, params = {}) { return this.call("cdp", { method, params }); }

  close() { this.conn.close(1000); }
}

// ------------------------------------------------------------------ Relay

export class Relay {
  static async start({ extId = null } = {}) {
    const r = new Relay(extId);
    await new Promise((res, rej) => { r.server.once("error", rej); r.server.listen(0, "127.0.0.1", res); });
    r.port = r.server.address().port;
    return r;
  }

  constructor(extId) {
    this.extId = extId;
    this.uuid = crypto.randomUUID();
    this.nonce = crypto.randomBytes(18).toString("base64url");
    this.sessions = [];
    this.upgrades = 0; // every upgrade attempt, accepted or not
    this.waiters = [];
    this.server = http.createServer((req, res) => {
      if (req.url.split("?")[0] === "/fixture.html") { res.writeHead(200, { "content-type": "text/html" }); res.end(FIXTURE_HTML); return; }
      res.writeHead(404); res.end();
    });
    this.server.on("upgrade", (req, socket) => this.#upgrade(req, socket));
  }

  get relayUrl() { return `ws://127.0.0.1:${this.port}/ext/${this.uuid}`; }
  get fixtureUrl() { return `http://127.0.0.1:${this.port}/fixture.html`; }

  connectUrl(run, { relay = this.relayUrl, nonce = this.nonce } = {}) {
    const q = new URLSearchParams({ relay, run, nonce });
    return `chrome-extension://${this.extId}/connect.html?${q}`;
  }

  #upgrade(req, socket) {
    this.upgrades++;
    const origin = req.headers.origin ?? "";
    const key = req.headers["sec-websocket-key"];
    // What the real runner must check (PROTOCOL.md section 5): the exact
    // path, a loopback Host, a WebSocket upgrade, and this extension's Origin.
    const okPath = req.url === `/ext/${this.uuid}`;
    const okOrigin = this.extId ? origin === `chrome-extension://${this.extId}` : origin.startsWith("chrome-extension://");
    const okHost = req.headers.host === `127.0.0.1:${this.port}`;
    if (!okPath || !okOrigin || !okHost || !key || (req.headers.upgrade ?? "").toLowerCase() !== "websocket") {
      socket.end("HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
      return;
    }
    const accept = crypto.createHash("sha1").update(key + GUID).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    socket.setNoDelay(true);
    const s = new Session(new WsConn(socket, req), origin);
    this.sessions.push(s);
    const w = this.waiters; this.waiters = []; for (const f of w) f();
  }

  // The next session (in arrival order) not yet handed out.
  async nextSession(ms = 15_000) {
    this.handed ??= 0;
    const deadline = Date.now() + ms;
    while (this.sessions.length <= this.handed) {
      if (Date.now() > deadline) throw new Error("timed out waiting for the extension to connect");
      await new Promise((res) => { this.waiters.push(res); setTimeout(res, 200); });
    }
    return this.sessions[this.handed++];
  }

  close() {
    for (const s of this.sessions) if (!s.closed) s.conn.close(1001);
    this.server.close();
  }
}

// ------------------------------------------------------ standard checks

// The calls every "allow" case makes: read the title, click the button by
// coordinates, check the page changed, and try a forbidden method.
export async function standardChecks(s, log = console.log) {
  const title = await s.cdp("Runtime.evaluate", { expression: "document.title", returnByValue: true });
  log("Runtime.evaluate document.title ->", JSON.stringify(title.value?.result?.value));
  if (title.value?.result?.value !== "CS fixture") throw new Error("title was not 'CS fixture': " + JSON.stringify(title));

  const box = await s.cdp("Runtime.evaluate", {
    expression: "JSON.stringify((r=>({x:r.left+r.width/2,y:r.top+r.height/2}))(document.getElementById('b').getBoundingClientRect()))",
    returnByValue: true,
  });
  const { x, y } = JSON.parse(box.value.result.value);
  for (const type of ["mousePressed", "mouseReleased"]) {
    const r = await s.cdp("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
    if (!r.ok) throw new Error(`${type} failed: ${r.error}`);
  }
  log(`Input.dispatchMouseEvent click at ${x},${y}`);

  const after = await s.cdp("Runtime.evaluate", { expression: "document.getElementById('h').textContent", returnByValue: true });
  log("heading after click ->", JSON.stringify(after.value?.result?.value));
  if (after.value?.result?.value !== "Clicked 1") throw new Error("click did not change the page: " + JSON.stringify(after));

  const bad = await s.cdp("Storage.clearDataForOrigin", { origin: "http://127.0.0.1", storageTypes: "all" });
  log("Storage.clearDataForOrigin ->", JSON.stringify({ ok: bad.ok, error: bad.error }));
  if (bad.ok !== false || bad.error !== "not allowed: Storage.clearDataForOrigin") throw new Error("Storage.clearDataForOrigin was not refused");
}

// ----------------------------------------------------------------- CLI

async function main() {
  const argv = process.argv.slice(2);
  const opt = (name) => { const i = argv.indexOf(name); return i >= 0 ? argv[i + 1] : null; };
  const relay = await Relay.start({ extId: opt("--ext-id") });
  const run = opt("--run") ?? "Manual run";
  console.log("fixture:", relay.fixtureUrl);
  console.log("connect:", relay.connectUrl(run));
  for (;;) {
    const s = await relay.nextSession(24 * 3600_000);
    s.conn.onmessage = ((orig) => (t) => { console.log("<-", t.length > 300 ? t.slice(0, 300) + "…" : t); orig(t); })(s.conn.onmessage);
    const first = await s.waitFor(() => true, 10_000, "first frame");
    if (first.type !== "hello") { console.log("not a hello:", first.type); continue; }
    console.log("hello nonce matches:", first.nonce === relay.nonce, "origin:", s.origin);
    if (argv.includes("--no-checks")) { /* just watch */ }
    else {
      try { await standardChecks(s); console.log("standard checks: PASS"); } catch (e) { console.log("standard checks: FAIL", e.message); }
    }
    if (!argv.includes("--hold")) { await s.call("detach"); }
    await s.waitClosed(24 * 3600_000).catch(() => {});
    console.log("socket closed");
  }
}

if (import.meta.url === `file://${process.argv[1]}`) main();
