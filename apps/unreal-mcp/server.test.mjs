// Side-file test for server.mjs: the real MCP server over stdio, against the
// real plugin code running in tests/fake_editor.py.
// Run: node --test apps/unreal-mcp/server.test.mjs   (needs python3)
import test, { before, after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { findProject, installPlugin, logLines, testResults } from "./server.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SERVER = path.join(HERE, "server.mjs");
const PYTHON = process.platform === "win32" ? "python" : "python3";
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "cs-unreal-"));
const uproject = path.join(tmp, "Demo.uproject");
let editor, mcp;

function startMcp(args) {
  const p = spawn(process.execPath, [SERVER, ...args], { stdio: ["pipe", "pipe", "inherit"] });
  const waiting = new Map();
  let next = 1;
  readline.createInterface({ input: p.stdout }).on("line", (l) => { const m = JSON.parse(l); waiting.get(m.id)?.(m); });
  const send = (method, params) => new Promise((r) => { const id = next++; waiting.set(id, r); p.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`); });
  const call = async (name, args = {}) => {
    const { result } = await send("tools/call", { name, arguments: args });
    const text = result.content.find((c) => c.type === "text")?.text;
    return { ...result, text, json: result.isError ? undefined : JSON.parse(text) };
  };
  return { send, call, end: () => p.stdin.end() };
}

before(async () => {
  fs.writeFileSync(uproject, "{}");
  mcp = startMcp(["--project", uproject]);
});
after(() => { mcp.end(); editor?.kill(); fs.rmSync(tmp, { recursive: true, force: true }); });

test("U9: the server tells the agent to use Commonshell memory", async () => {
  const { result } = await mcp.send("initialize", { protocolVersion: "2025-06-18" });
  assert.equal(result.serverInfo.name, "commonshell-unreal");
  assert.match(result.instructions, /memory_search[\s\S]*memory_record/);
});

test("U1: says what is missing, step by step", async () => {
  let s = (await mcp.call("unreal_status")).json;
  assert.equal(s.connected, false);
  assert.match(s.next, /unreal_install/);
  await mcp.call("unreal_install", { project: uproject });
  s = (await mcp.call("unreal_status")).json;
  assert.match(s.next, /[Oo]pen .*Demo\.uproject/);
  const r = await mcp.call("unreal_actors");
  assert.equal(r.isError, true);
  assert.match(r.text, /[Oo]pen .*Demo\.uproject/);
});

test("U2: install adds only the plugin, without tests, and can be repeated", () => {
  const before = fs.readFileSync(uproject, "utf8");
  installPlugin(uproject);
  assert.equal(fs.readFileSync(uproject, "utf8"), before);
  assert.deepEqual(fs.readdirSync(path.join(tmp, "Plugins")), ["CommonshellUnreal"]);
  const files = fs.readdirSync(path.join(tmp, "Plugins/CommonshellUnreal"), { recursive: true }).map(String);
  assert.ok(files.includes(path.join("Content", "Python", "init_unreal.py")));
  assert.deepEqual(files.filter((f) => /\.test\.|__pycache__/.test(f)), []);
  assert.throws(() => installPlugin(path.join(tmp, "Nope.uproject")), /no project/);
});

test("a project is found from a file, a folder, or not at all", () => {
  assert.equal(findProject(uproject), uproject);
  assert.equal(findProject(tmp), uproject);
  assert.equal(findProject(os.tmpdir() + "/nothing-here"), undefined);
});

test("U3-U7 through the running editor", async (t) => {
  editor = spawn(PYTHON, [path.join(HERE, "tests/fake_editor.py"), tmp], { stdio: ["ignore", "pipe", "inherit"] });
  await new Promise((r) => editor.stdout.once("data", r));

  await t.test("U1: connected", async () => {
    const s = (await mcp.call("unreal_status")).json;
    assert.equal(s.connected, true);
    assert.equal(s.project, "Demo");
  });
  await t.test("U4, U5: build a small scene", async () => {
    await mcp.call("unreal_create_material", { path: "/Game/M_Glow", color: { r: 1, g: 0.4, b: 0 }, glow: 5 });
    const made = await mcp.call("unreal_spawn", { what: "/Engine/BasicShapes/Cube", label: "Beacon", location: { z: 100 }, material: "/Game/M_Glow" });
    assert.equal(made.json.location.z, 100);
    const again = await mcp.call("unreal_spawn", { what: "PointLight", label: "Beacon" });
    assert.equal(again.isError, true);
    assert.match(again.text, /already labelled/);
    assert.equal((await mcp.call("unreal_actors", { query: "beacon" })).json.total, 1);
  });
  await t.test("U6: play returns once the game runs, and once it has stopped", async () => {
    assert.equal((await mcp.call("unreal_play", { action: "start" })).json.playing, true);
    assert.equal((await mcp.call("unreal_actor", { label: "Beacon" })).json.world, "game");
    assert.equal((await mcp.call("unreal_play", { action: "stop" })).json.playing, false);
  });
  await t.test("U7: a screenshot comes back as a picture and a file", async () => {
    const r = await mcp.call("unreal_screenshot", { name: "../../evil name" });
    assert.equal(r.content.find((c) => c.type === "image").mimeType, "image/png");
    assert.equal(path.dirname(r.json.file), path.join(tmp, "Saved", "Commonshell", "screenshots"));
    assert.ok(fs.existsSync(r.json.file));
  });
  await t.test("U7: automation tests give pass and fail by name", async () => {
    const r = (await mcp.call("unreal_run_tests", { filter: "Demo.Door" })).json;
    assert.equal(r.finished, true);
    assert.deepEqual(r.tests, [{ test: "Demo.Door.Opens", passed: true }, { test: "Demo.Door.Locks", passed: false }]);
    assert.equal((await mcp.call("unreal_run_tests", { filter: "A;Quit" })).isError, true, "a filter can't carry another command");
  });
  await t.test("U7: the log, errors only", async () => {
    const r = (await mcp.call("unreal_logs", { errors: true })).json;
    assert.equal(r.lines.length, 1);
    assert.match(r.lines[0], /Locks/);
  });
  await t.test("U8: smoke.side passes from the tool and from the command line", async () => {
    const file = path.join(HERE, "tests/smoke.side");
    const r = await mcp.call("unreal_run_side", { file });
    assert.equal(r.json.passed, true, r.text);
    const cli = spawnSync(process.execPath, [SERVER, "--project", tmp, "--side", file], { encoding: "utf8" });
    assert.equal(cli.status, 0, cli.stderr + cli.stdout);
  });
  await t.test("U8: a failing .side file fails the command, and leaves the game stopped", async () => {
    const file = path.join(tmp, "bad.side");
    fs.writeFileSync(file, JSON.stringify({ tests: [{ name: "x", commands: [{ command: "play" }, { command: "nope" }] }] }));
    const cli = spawnSync(process.execPath, [SERVER, "--project", tmp, "--side", file], { encoding: "utf8" });
    assert.equal(cli.status, 1);
    assert.match(cli.stdout, /unknown command nope/);
    assert.equal((await mcp.call("unreal_status")).json.playing, false);
  });
  await t.test("U1: the editor quit: says so instead of hanging", async () => {
    editor.kill("SIGKILL");
    await new Promise((r) => editor.once("exit", r));
    const r = await mcp.call("unreal_actors");
    assert.equal(r.isError, true);
    assert.match(r.text, /[Oo]pen .*Demo\.uproject/);
  });
});

test("log and test-result lines are parsed", () => {
  assert.deepEqual(logLines("a\nLogX: Error: b\nLogY: Warning: c\nFatal error: d\n", { errors: true }), ["LogX: Error: b", "Fatal error: d"]);
  assert.deepEqual(logLines("a\nb\nc\n", { lines: 2 }), ["b", "c"]);
  assert.deepEqual(testResults("x Result={Passed} Name={N} Path={P.N}\n").tests, [{ test: "P.N", passed: true }]);
});
