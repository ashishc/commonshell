// The one-file download: commonshell-browser.mjs, built in the popup from the
// extension's own files (client/ and pkg/), so an agent needs nothing from
// npm. The file carries the client, the MCP server and the link (wasm),
// gzipped; on first use it unpacks them to ~/.cache/commonshell-browser/<id>/
// and runs from there.
//
//   import { mcp, connect } from "./commonshell-browser.mjs";   // as a library
//   node commonshell-browser.mjs --mcp                           // the MCP server
//   node commonshell-browser.mjs                                 // JSON lines (Python)

export const BUNDLE_FILES = ["index.mjs", "server.mjs", "movie.mjs", "pkg/cs_web.js", "pkg/cs_web_bg.wasm"];
const SOURCE = { "index.mjs": "client/index.mjs", "server.mjs": "client/server.mjs", "movie.mjs": "client/movie.mjs", "pkg/cs_web.js": "pkg/cs_web.js", "pkg/cs_web_bg.wasm": "pkg/cs_web_bg.wasm" };

async function gzip(bytes) {
  const s = new Blob([bytes]).stream().pipeThrough(new CompressionStream("gzip"));
  return new Uint8Array(await new Response(s).arrayBuffer());
}

function base64(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i += 0x8000) out += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(out);
}

/** The file's text. `read(path)` gives the bytes of an extension file. */
export async function buildBundle(read = async (p) => new Uint8Array(await (await fetch(p)).arrayBuffer()), version = "0") {
  const files = {};
  for (const name of BUNDLE_FILES) files[name] = base64(await gzip(await read(SOURCE[name])));
  const json = JSON.stringify(files);
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(json)));
  const id = [...hash.slice(0, 8)].map((b) => b.toString(16).padStart(2, "0")).join("");
  return `#!/usr/bin/env node
// commonshell-browser ${version}, in one file (Apache-2.0): use a Chrome that runs the
// Commonshell Browser Link extension from JavaScript, over an end-to-end
// encrypted peer-to-peer link. Node 22+.
//
//   import { mcp } from "./commonshell-browser.mjs";
//   const b = await mcp("csb1.…");                     // the code from the popup
//   console.log(await b.tools());                      // the MCP tools and inputs
//   await b.call("browser_start", { name: "My script" });
//   await b.call("browser_navigate", { url: "https://example.com/" });
//   console.log(await b.call("browser_snapshot"));
//   await b.call("browser_stop");
//   b.close();
//
// Also: connect(code) for the tab itself (navigate, evaluate, cdp,
// screenshot), \`node commonshell-browser.mjs --mcp\` as an MCP server (env
// COMMONSHELL_BROWSER_CODE), and \`node commonshell-browser.mjs\` for JSON lines.
// It unpacks its files once to ~/.cache/commonshell-browser/${id}/.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath, pathToFileURL } from "node:url";

const FILES = ${json};
const dir = path.join(process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache"), "commonshell-browser", "${id}");
if (!fs.existsSync(path.join(dir, "ok"))) {
  const tmp = \`\${dir}.\${process.pid}.tmp\`;
  for (const [name, data] of Object.entries(FILES)) {
    fs.mkdirSync(path.dirname(path.join(tmp, name)), { recursive: true });
    fs.writeFileSync(path.join(tmp, name), zlib.gunzipSync(Buffer.from(data, "base64")));
  }
  fs.writeFileSync(path.join(tmp, "ok"), "");
  try { fs.renameSync(tmp, dir); } catch { fs.rmSync(tmp, { recursive: true, force: true }); }
}
const lib = await import(pathToFileURL(path.join(dir, "index.mjs")).href);
export const { connect, mcp, serveLines } = lib;

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === "--mcp") {
    process.argv.splice(1, 2, path.join(dir, "server.mjs"));
    await import(pathToFileURL(path.join(dir, "server.mjs")).href);
  } else serveLines();
}
`;
}
