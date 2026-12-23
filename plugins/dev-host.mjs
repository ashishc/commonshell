// Development stand-in for Commonshell's plugin host, so a plugin can be
// opened in an ordinary browser:  node plugins/dev-host.mjs [plugin-id] [port]
// Serves http://127.0.0.1:<port>/<id>/… from plugins/<id>/ and the same
// __data/ and __host/ endpoints the desktop app provides (text-to-speech is
// mocked, see below). Loopback only.

import { createReadStream, promises as fs } from "node:fs";
import { createServer } from "node:http";
import { homedir, tmpdir } from "node:os";
import { dirname, extname, join, normalize, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const id = process.argv[2] || "commonshell-video-editor";
const port = Number(process.argv[3] || 8977);
const CSP = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; " +
  "media-src 'self' blob: data: mediastream:; connect-src 'self' blob: data:; worker-src 'self' blob:; font-src 'self' data:; " +
  "object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'";
const root = join(here, id);
let screenRec = null;
const data = resolve(process.env.CS_PLUGIN_DATA || join(tmpdir(), "cs-plugin-data", id));
await fs.mkdir(data, { recursive: true });

const TYPES = {
  ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".json": "application/json",
  ".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".webp": "image/webp",
  ".mp4": "video/mp4", ".mov": "video/quicktime", ".webm": "video/webm", ".m4a": "audio/mp4", ".wav": "audio/wav", ".ogg": "audio/ogg",
};

/** Resolve a path under base, refusing anything that leaves it. */
function inside(base, rel) {
  const p = normalize(join(base, decodeURIComponent(rel)));
  return p === base || p.startsWith(base + sep) ? p : null;
}

async function sendFile(req, res, file) {
  const st = await fs.stat(file).catch(() => null);
  if (!st || !st.isFile()) return res.writeHead(404).end("not found");
  const type = TYPES[extname(file).toLowerCase()] || "application/octet-stream";
  const range = /bytes=(\d*)-(\d*)/.exec(req.headers.range || "");
  if (range) {
    const start = range[1] ? Number(range[1]) : Math.max(0, st.size - Number(range[2]));
    const end = range[1] && range[2] ? Math.min(Number(range[2]), st.size - 1) : st.size - 1;
    if (start >= st.size) return res.writeHead(416, { "content-range": `bytes */${st.size}` }).end();
    res.writeHead(206, { "content-type": type, "content-length": end - start + 1, "content-range": `bytes ${start}-${end}/${st.size}`, "accept-ranges": "bytes" });
    return createReadStream(file, { start, end }).pipe(res);
  }
  // The same Content-Security-Policy the app serves plugins with (apps/desktop/src-tauri/src/plugins.rs CSP),
  // so an inline script that the app would block is blocked here too.
  const csp = type.startsWith("text/html") ? { "content-security-policy": CSP } : {};
  res.writeHead(200, { "content-type": type, "content-length": st.size, "accept-ranges": "bytes", "cache-control": "no-store", ...csp });
  createReadStream(file).pipe(res);
}

// ---------- text-to-speech stand-in ----------
// Same endpoints as the desktop host's Kokoro engine, with a fake model: the
// "download" takes about 2 s, and speech is one soft beep per word (~0.4 s a
// word at 1×), so the editor can be tried and tested without the real model.
// CS_TTS_READY=1 starts with the model already "downloaded".
const VOICES = [
  ["af_heart", "Heart", "en-US", "female"], ["af_bella", "Bella", "en-US", "female"], ["af_nicole", "Nicole", "en-US", "female"],
  ["am_michael", "Michael", "en-US", "male"], ["am_fenrir", "Fenrir", "en-US", "male"],
  ["bf_emma", "Emma", "en-GB", "female"], ["bf_isabella", "Isabella", "en-GB", "female"],
  ["bm_george", "George", "en-GB", "male"], ["bm_fable", "Fable", "en-GB", "male"],
].map(([id, name, language, gender]) => ({ id, name, language, gender }));
const MODEL_BYTES = 92_361_116;
const model = { ready: process.env.CS_TTS_READY === "1", downloading: false, received: 0, total: MODEL_BYTES, error: null };

function wav(samples, rate) {
  const buf = Buffer.alloc(44 + samples.length * 2);
  buf.write("RIFF", 0); buf.writeUInt32LE(36 + samples.length * 2, 4); buf.write("WAVE", 8);
  buf.write("fmt ", 12); buf.writeUInt32LE(16, 16); buf.writeUInt16LE(1, 20); buf.writeUInt16LE(1, 22);
  buf.writeUInt32LE(rate, 24); buf.writeUInt32LE(rate * 2, 28); buf.writeUInt16LE(2, 32); buf.writeUInt16LE(16, 34);
  buf.write("data", 36); buf.writeUInt32LE(samples.length * 2, 40);
  samples.forEach((v, i) => buf.writeInt16LE(Math.round(Math.max(-1, Math.min(1, v)) * 32767), 44 + i * 2));
  return buf;
}

function speak(text, voice, speed) {
  const rate = 24000;
  const words = text.trim().split(/\s+/).filter(Boolean);
  const per = 0.4 / speed;
  const base = 180 + (VOICES.findIndex((v) => v.id === voice) % 5) * 40;
  const out = new Float32Array(Math.ceil(words.length * per * rate));
  words.forEach((w, k) => {
    const f = base * (1 + (w.length % 4) * 0.06);
    const n = Math.floor(per * 0.7 * rate);
    for (let i = 0; i < n; i++) {
      const env = Math.sin((Math.PI * i) / n);
      out[Math.floor(k * per * rate) + i] = 0.2 * env * Math.sin((2 * Math.PI * f * i) / rate);
    }
  });
  return wav(out, rate);
}

async function tts(req, res, sub) {
  const json = (code, v) => res.writeHead(code, { "content-type": "application/json" }).end(JSON.stringify(v));
  if (req.method === "GET" && sub === "/voices") return json(200, VOICES);
  if (req.method === "GET" && sub === "/status") return json(200, model);
  if (req.method === "POST" && sub === "/prepare") {
    if (!model.ready && !model.downloading) {
      model.downloading = true;
      model.error = null;
      const timer = setInterval(() => {
        model.received = Math.min(MODEL_BYTES, model.received + MODEL_BYTES / 10);
        if (model.received >= MODEL_BYTES) {
          clearInterval(timer);
          Object.assign(model, { ready: true, downloading: false });
          console.log("tts: model ready (fake)");
        }
      }, 200);
    }
    return json(202, model);
  }
  if (req.method === "POST" && sub === "") {
    let body = "";
    for await (const chunk of req) body += chunk;
    let p;
    try { p = JSON.parse(body); } catch { return res.writeHead(400).end("the request isn't JSON"); }
    if (!model.ready) return res.writeHead(409).end("the voice model isn't downloaded");
    const text = String(p.text ?? "");
    if (!text.trim()) return res.writeHead(400).end("There's no text to read.");
    if (text.length > 5000) return res.writeHead(400).end("The text is longer than 5000 characters.");
    if (!VOICES.some((v) => v.id === p.voice)) return res.writeHead(400).end(`There's no voice called ${p.voice}.`);
    const speed = Math.min(2, Math.max(0.5, Number(p.speed) || 1));
    await new Promise((r) => setTimeout(r, 400)); // like a real model, it takes a moment
    const out = speak(text, p.voice, speed);
    console.log(`tts: ${p.voice} ${speed}x, ${text.split(/\s+/).length} words`);
    return res.writeHead(200, { "content-type": "audio/wav", "content-length": out.length }).end(out);
  }
  return res.writeHead(404).end("not found");
}

createServer(async (req, res) => {
  try {
    const u = new URL(req.url, "http://127.0.0.1");
    const prefix = `/${id}/`;
    if (!u.pathname.startsWith(prefix)) return res.writeHead(302, { location: prefix + "index.html" }).end();
    const rel = u.pathname.slice(prefix.length);
    if (rel.startsWith("__data/")) {
      const p = inside(data, rel.slice(7));
      if (!p) return res.writeHead(403).end("outside the plugin's folder");
      if (req.method === "GET" && u.search === "?list") {
        const names = await fs.readdir(p).catch(() => null);
        if (!names) return res.writeHead(404).end("[]");
        const out = await Promise.all(names.map(async (name) => {
          const st = await fs.stat(join(p, name));
          return { name, dir: st.isDirectory(), size: st.size, modified: st.mtime.toISOString() };
        }));
        return res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(out));
      }
      if (req.method === "GET") return sendFile(req, res, p);
      if (req.method === "PUT") {
        await fs.mkdir(dirname(p), { recursive: true });
        const tmp = `${p}.part`;
        const fh = await fs.open(tmp, "w");
        for await (const chunk of req) await fh.write(chunk);
        await fh.close();
        await fs.rename(tmp, p);
        return res.writeHead(204).end();
      }
      if (req.method === "DELETE") {
        await fs.rm(p, { recursive: true, force: true });
        return res.writeHead(204).end();
      }
      return res.writeHead(405).end();
    }
    if (rel.startsWith("__host/tts")) return tts(req, res, rel.slice("__host/tts".length));
    if (rel.startsWith("__host/screen/")) {
      // The desktop's native recorder, mocked: CS_SCREEN=native records (copies SCREEN_FIXTURE
      // when stopped), CS_SCREEN=denied answers like a Mac without the permission; otherwise 501.
      const mode = process.env.CS_SCREEN;
      const route = rel.slice("__host/screen/".length);
      if (mode !== "native" && mode !== "denied") return res.writeHead(501).end("no native recorder");
      if (route === "start") {
        if (mode === "denied") return res.writeHead(403, { "content-type": "application/json" }).end('{"error":"permission"}');
        const path = u.searchParams.get("path");
        const p = inside(data, path);
        if (!p || !path.endsWith(".mov")) return res.writeHead(400).end("bad path");
        screenRec = { path, p, state: "recording" };
        return res.writeHead(202).end();
      }
      if (route === "status") {
        const r = screenRec ?? { state: "idle" };
        if (r.state !== "recording") screenRec = null;
        return res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ state: r.state, path: r.path }));
      }
      if ((route === "stop" || route === "cancel") && screenRec) {
        const r = screenRec;
        if (route === "cancel") r.state = "cancelled";
        else {
          await fs.mkdir(dirname(r.p), { recursive: true });
          await fs.copyFile(process.env.SCREEN_FIXTURE, r.p);
          r.state = "done";
        }
        return res.writeHead(202).end();
      }
      return res.writeHead(404).end();
    }
    if (rel.startsWith("__host/reveal")) {
      console.log("reveal", u.searchParams.get("path"));
      return res.writeHead(204).end();
    }
    const p = inside(root, rel || "index.html");
    if (!p) return res.writeHead(403).end();
    return sendFile(req, res, p);
  } catch (e) {
    res.writeHead(500).end(String(e?.message || e));
  }
}).listen(port, "127.0.0.1", () => console.log(`http://127.0.0.1:${port}/${id}/index.html  data: ${data.replace(homedir(), "~")}`));
