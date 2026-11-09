// Test-only bridge for tests/harness/team.html: POST /team {name, args} →
// `pf team api <name> <args>` with the caller's environment (point
// PF_MEMORY_HOME / PF_LIBRARY_HOME at a test profile). Listens on 127.0.0.1 only.
// Usage: PF_BIN=target/debug/pf node tests/harness/team-bridge.mjs
import { execFile } from "node:child_process";
import { createServer } from "node:http";

const pf = process.env.PF_BIN || "pf";
createServer((req, res) => {
  const cors = { "access-control-allow-origin": "*", "access-control-allow-headers": "content-type" };
  if (req.method === "OPTIONS") return res.writeHead(204, cors).end();
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    const { name, args } = JSON.parse(body || "{}");
    execFile(pf, ["team", "api", name, JSON.stringify(args ?? {})], { maxBuffer: 64 << 20, timeout: 600_000 }, (err, stdout, stderr) => {
      const ok = !err;
      res.writeHead(ok ? 200 : 500, { ...cors, "content-type": "application/json" });
      res.end(ok ? stdout : JSON.stringify({ error: (stderr || String(err)).replace(/^Error: /, "").trim() }));
    });
  });
}).listen(4891, "127.0.0.1", () => console.log("team bridge on 127.0.0.1:4891"));
