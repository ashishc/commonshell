// Test-only bridge for tests/harness/team.html: POST /team {name, args} →
// `cs team api <name> <args>` with the caller's environment (point
// CS_MEMORY_HOME / CS_LIBRARY_HOME at a test profile). Listens on 127.0.0.1 only.
// Usage: CS_BIN=target/debug/cs node tests/harness/team-bridge.mjs
import { execFile } from "node:child_process";
import { createServer } from "node:http";

const cs = process.env.CS_BIN || "cs";
// TEAM_BRIDGE_PORT: where to listen (team.html?bridge=<port> calls it there).
const port = Number(process.env.TEAM_BRIDGE_PORT || 4891);
createServer((req, res) => {
  const cors = { "access-control-allow-origin": "*", "access-control-allow-headers": "content-type" };
  if (req.method === "OPTIONS") return res.writeHead(204, cors).end();
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    const { name, args } = JSON.parse(body || "{}");
    execFile(cs, ["team", "api", name, JSON.stringify(args ?? {})], { maxBuffer: 64 << 20, timeout: 600_000 }, (err, stdout, stderr) => {
      const ok = !err;
      res.writeHead(ok ? 200 : 500, { ...cors, "content-type": "application/json" });
      res.end(ok ? stdout : JSON.stringify({ error: (stderr || String(err)).replace(/^Error: /, "").trim() }));
    });
  });
}).listen(port, "127.0.0.1", () => console.log(`team bridge on 127.0.0.1:${port}`));
