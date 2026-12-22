#!/usr/bin/env node
// Commonshell Unreal MCP: lets any MCP client (Claude Code, Cursor, Codex, ...)
// see and change the Unreal project open in the editor on this computer, play
// it, and test it with .side files. It talks to the CommonshellUnreal plugin
// (plugin/, Python only) on 127.0.0.1. See SPEC.md.
//
//   commonshell-unreal-mcp --project <Game.uproject>              the MCP server
//   commonshell-unreal-mcp --install <Game.uproject>              add the plugin
//   commonshell-unreal-mcp --project <…> --side <f> [--test <n>]  run a .side file

import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";
import { runSide } from "./side.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const VERSION = "0.1.0";
const PLUGIN = "CommonshellUnreal";
const CALL_MS = 120_000;
const arg = (name) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : undefined; };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const INSTRUCTIONS = `Tools for the Unreal project open in the editor on this computer. Start with unreal_status.
Loop: change something, unreal_play start, look (unreal_screenshot, unreal_actor, unreal_logs errors), unreal_play stop, fix.
Edits are refused while the game plays. Turn what you checked by hand into a .side file and run it with unreal_run_side.
Before you start, search Commonshell memory (memory_search) for this project and Unreal. As soon as something works, fails or is decided, record it (memory_record).
From Unreal 5.8, Epic's own MCP server has more editor tools (Blueprint graphs, Niagara, Sequencer); use it next to this one if it is set up.`;

// ------------------------------------------------------------ the project

/** The .uproject at `where`: the file itself, or the only one in that folder. */
export function findProject(where) {
  const at = path.resolve(where);
  if (at.endsWith(".uproject")) return fs.existsSync(at) ? at : undefined;
  let names = [];
  try { names = fs.readdirSync(at).filter((n) => n.endsWith(".uproject")); } catch { /* no such folder */ }
  return names.length === 1 ? path.join(at, names[0]) : undefined;
}

let project = findProject(arg("--project") ?? process.env.COMMONSHELL_UNREAL_PROJECT ?? process.cwd());
const inProject = (...parts) => path.join(path.dirname(project), ...parts);

/** Copies the plugin into the project's Plugins folder. Changes nothing else there. */
export function installPlugin(where) {
  const file = findProject(where);
  if (!file) throw new Error(`no project at ${where}: pass a .uproject file, or a folder with one in it`);
  const to = path.join(path.dirname(file), "Plugins", PLUGIN);
  fs.rmSync(to, { recursive: true, force: true }); // our own folder only: an older version's files must not stay
  fs.cpSync(path.join(HERE, "plugin", PLUGIN), to, { recursive: true, filter: (f) => !/\.test\.|__pycache__/.test(path.basename(f)) });
  return { project: file, plugin: to };
}

/** What to do next when the editor can't be reached. */
function missing() {
  if (!project) return "No Unreal project: call unreal_status with project set to a .uproject file.";
  if (!fs.existsSync(inProject("Plugins", PLUGIN))) return `The plugin isn't in this project: call unreal_install with project ${project}.`;
  return `The editor isn't running with the plugin. Open ${project} in Unreal; if it is open already, restart it so it loads the plugin.`;
}

// ------------------------------------------------------------- the editor

async function editor(op, args = {}) {
  let bridge;
  try { bridge = JSON.parse(fs.readFileSync(inProject("Saved", "Commonshell", "bridge.json"), "utf8")); } catch { throw new Error(missing()); }
  let res;
  try {
    res = await fetch(`http://127.0.0.1:${bridge.port}/`, {
      method: "POST",
      headers: { "X-Commonshell-Token": bridge.token },
      body: JSON.stringify({ op, args }),
      signal: AbortSignal.timeout(CALL_MS),
    });
  } catch (e) {
    if (e.name === "TimeoutError") throw new Error(`Unreal did not answer in ${CALL_MS / 1000} s; it may be busy (compiling shaders) or showing a dialog`);
    throw new Error(missing());
  }
  const { ok, result, error } = await res.json();
  if (!ok) throw new Error(error);
  return result;
}

async function play(action) {
  await editor("play", { action });
  for (const end = Date.now() + 60_000; Date.now() < end; await sleep(100)) {
    const { playing } = await editor("status");
    if (playing === (action === "start")) return { playing };
  }
  throw new Error(`the game did not ${action} in 60 s; look at unreal_logs`);
}

async function screenshot(name = "screenshot", size = {}) {
  const dir = inProject("Saved", "Commonshell", "screenshots");
  fs.mkdirSync(dir, { recursive: true });
  const file = path.join(dir, `${name.replace(/[^\w-]+/g, "_").slice(0, 80)}-${Date.now()}.png`);
  await editor("screenshot", { file, ...size });
  // Unreal writes the file some frames later: wait until it stops growing.
  let last = -1;
  for (const end = Date.now() + 20_000; Date.now() < end; await sleep(150)) {
    const now = fs.statSync(file, { throwIfNoEntry: false })?.size ?? 0;
    if (now > 0 && now === last) return file;
    last = now;
  }
  throw new Error("Unreal took no picture in 20 s; its window must be open and not minimized");
}

// ---------------------------------------------------------------- the log

async function logFile() {
  const { logDir, project: name } = await editor("status");
  return path.join(logDir, `${name}.log`);
}
const logSize = (file) => fs.statSync(file, { throwIfNoEntry: false })?.size ?? 0;
function logFrom(file, mark) {
  const size = logSize(file);
  if (size <= mark) return "";
  const fd = fs.openSync(file, "r");
  try {
    const buf = Buffer.alloc(size - mark);
    return buf.toString("utf8", 0, fs.readSync(fd, buf, 0, buf.length, mark));
  } finally { fs.closeSync(fd); }
}

export function logLines(text, { errors = false, query = "", lines = 100 } = {}) {
  return text.split(/\r?\n/)
    .filter((l) => l && (!errors || /\b(Error|Fatal):|Fatal error/.test(l)) && l.toLowerCase().includes(query.toLowerCase()))
    .slice(-lines);
}

export function testResults(text) {
  const tests = [...text.matchAll(/Result=\{(\w+)\} Name=\{[^}]*\} Path=\{([^}]*)\}/g)]
    .map(([, result, test]) => ({ test, passed: /^(Success|Passed)$/.test(result) }));
  return { finished: /Automation Test Queue Empty|TEST COMPLETE/.test(text), tests };
}

async function runTests(filter, seconds = 300) {
  if (/[;\r\n]/.test(filter)) throw new Error("a filter is test names joined with +, e.g. Project.Door");
  const file = await logFile();
  const mark = logSize(file);
  await editor("console", { command: `Automation RunTest ${filter}` });
  let r;
  for (const end = Date.now() + seconds * 1000; ; await sleep(300)) {
    r = testResults(logFrom(file, mark));
    if (r.finished || Date.now() > end) break;
  }
  return { ...r, passed: r.finished && r.tests.length > 0 && r.tests.every((t) => t.passed) };
}

// -------------------------------------------------------------- .side files

function makeGame() {
  return {
    play,
    status: () => editor("status"),
    openLevel: (p) => editor("level", { action: "open", path: p }),
    console: async (command) => { await editor("console", { command }); },
    actorExists: async (label) => (await editor("actors", { query: label, limit: 100_000 })).actors.some((a) => a.label === label),
    property: async (label, name) => (await editor("actor", { label, properties: [name] })).properties[name],
    screenshot: (name) => screenshot(name),
    logMark: async () => logSize(await logFile()),
    logSince: async (mark) => logFrom(await logFile(), mark),
  };
}
const sideFile = (file, only) => runSide(JSON.parse(fs.readFileSync(file, "utf8")), makeGame(), { only });

// ------------------------------------------------------------------ tools

const str = (description) => ({ type: "string", description });
const num = (description) => ({ type: "number", description });
const xyz = (description) => ({ type: "object", description, properties: { x: { type: "number" }, y: { type: "number" }, z: { type: "number" } } });
const LABEL = str("The actor's label in the level (the name in the Outliner)");
const PLACE = {
  location: xyz("Centimeters; Z is up. Axes you leave out keep their value (0 for a new actor)"),
  rotation: { type: "object", description: "Degrees", properties: { roll: { type: "number" }, pitch: { type: "number" }, yaw: { type: "number" } } },
  scale: xyz("1 is the original size"),
  material: str("Material to put on its meshes, e.g. /Game/M_Glow"),
  properties: { type: "object", description: "Editor properties in snake_case, component.property for a component's: {\"light_component.intensity\": 5000}. A value starting with / is an asset." },
};
const QUERY = str("Only names or classes with this text");
const tool = (name, description, properties = {}, required = [], hints = {}) => ({ name, description, inputSchema: { type: "object", properties, required }, annotations: { openWorldHint: false, ...hints } });
const READ = { readOnlyHint: true };

export const TOOLS = [
  tool("unreal_status", "Is the editor connected? The engine version, project, open level and whether the game is playing; or what to do to connect.", { project: str("A .uproject file, to switch to that project") }, [], READ),
  tool("unreal_install", "Add the Commonshell plugin (Python only, nothing to compile) to a project. Restart the editor after.", { project: str("The .uproject file") }, ["project"]),
  tool("unreal_assets", "List assets in the project.", { folder: str("Default /Game"), query: QUERY, limit: num("Default 100") }, [], READ),
  tool("unreal_actors", "List the actors in the open level, or in the running game while it plays.", { query: QUERY, limit: num("Default 100") }, [], READ),
  tool("unreal_actor", "One actor: transform, components, and the properties you name.", { label: LABEL, properties: { type: "array", items: { type: "string" }, description: "e.g. hidden, light_component.intensity" } }, ["label"], READ),
  tool("unreal_spawn", "Add an actor to the open level (one undo step).", { what: str("A mesh or Blueprint (/Engine/BasicShapes/Cube, /Game/BP_Door), or a class (PointLight, /Script/MyGame.Door)"), label: LABEL, ...PLACE }, ["what", "label"]),
  tool("unreal_set_actor", "Change an actor in the open level (one undo step).", { label: LABEL, ...PLACE }, ["label"]),
  tool("unreal_delete_actor", "Delete an actor from the open level (one undo step).", { label: LABEL }, ["label"], { destructiveHint: true }),
  tool("unreal_create_material", "Create a material with Color, Metallic, Roughness and Glow parameters. Never overwrites.", { path: str("e.g. /Game/Materials/M_Glow"), color: { type: "object", description: "0 to 1, linear", properties: { r: { type: "number" }, g: { type: "number" }, b: { type: "number" } } }, metallic: num("0 to 1, default 0"), roughness: num("0 to 1, default 0.5"), glow: num("Emissive strength, default none") }, ["path"]),
  tool("unreal_create_blueprint", "Create a Blueprint class with a parent and default values. Never overwrites. For logic, write the parent in C++, or use Epic's MCP server to edit the graph.", { path: str("e.g. /Game/BP_Door"), parent: str("A class, as in unreal_spawn; default Actor"), defaults: PLACE.properties }, ["path"]),
  tool("unreal_level", "Save, open or make a level. Refuses to leave unsaved changes behind unless discard is true.", { action: { type: "string", enum: ["save", "open", "new"] }, path: str("For open and new, e.g. /Game/Maps/Arena"), discard: { type: "boolean", description: "Lose the open level's unsaved changes" } }, ["action"], { destructiveHint: true }),
  tool("unreal_play", "Start or stop the game in the editor (Play In Editor); returns once it has.", { action: { type: "string", enum: ["start", "stop"] } }, ["action"]),
  tool("unreal_console", "Run a console command in the game, or in the editor when it isn't playing. What it prints is in unreal_logs.", { command: str("e.g. stat fps") }, ["command"], { destructiveHint: true }),
  tool("unreal_screenshot", "A picture of the running game, or of the editor's viewport.", { name: str("For the file name"), width: num("Default 1280"), height: num("Default 720") }, [], READ),
  tool("unreal_logs", "The end of the project's log.", { errors: { type: "boolean", description: "Only errors" }, query: str("Only lines with this text"), lines: num("Default 100") }, [], READ),
  tool("unreal_run_tests", "Run Unreal automation tests and wait for them.", { filter: str("Test names or the start of them, joined with +"), seconds: num("Longest wait, default 300") }, ["filter"]),
  tool("unreal_run_side", "Run a .side test file against the game. Commands: open, play, stop, console, pause, waitForElementPresent, waitForElementNotPresent, assertElementPresent, assertElementNotPresent, assertText, waitForText, assertLogPresent, assertLogNotPresent, captureScreenshot. Locators: actor=Door, actor=Door@bIsOpen.", { file: str("Path of the .side file"), test: str("Only the test with this name") }, ["file"]),
  tool("unreal_python", "Run Python in the editor, for what the other tools don't do. `unreal` is imported; set `result` to return a value.", { code: str("Python source") }, ["code"], { destructiveHint: true }),
];

const json = (value) => ({ content: [{ type: "text", text: JSON.stringify(value, null, 1) }] });

async function runTool(name, args) {
  switch (name) {
    case "unreal_status":
      if (args.project) {
        const found = findProject(args.project);
        if (!found) throw new Error(`no project at ${args.project}`);
        project = found;
      }
      try { return json({ connected: true, ...(await editor("status")) }); } catch (e) { return json({ connected: false, project, next: e.message }); }
    case "unreal_install": {
      const done = installPlugin(args.project);
      project = done.project;
      return json({ ...done, next: `Open ${project} in Unreal (restart it if it is open), then call unreal_status.` });
    }
    case "unreal_play": return json(await play(args.action));
    case "unreal_screenshot": {
      const { name: label, ...size } = args;
      const file = await screenshot(label, size);
      return { content: [{ type: "image", data: fs.readFileSync(file, "base64"), mimeType: "image/png" }, ...json({ file }).content] };
    }
    case "unreal_logs": {
      const file = await logFile();
      return json({ file, lines: logLines(logFrom(file, 0), args) });
    }
    case "unreal_run_tests": return json(await runTests(args.filter, args.seconds));
    case "unreal_run_side": return json(await sideFile(args.file, args.test));
    default:
      if (!TOOLS.some((t) => t.name === name)) throw new Error(`unknown tool ${name}`);
      return json(await editor(name.slice("unreal_".length), args)); // the rest are the plugin's ops, by name
  }
}

// ------------------------------------------------------------------ stdio

function reply(id, result, error) {
  process.stdout.write(`${JSON.stringify(error ? { jsonrpc: "2.0", id, error } : { jsonrpc: "2.0", id, result })}\n`);
}

async function onMessage({ id, method, params = {} }) {
  if (id === undefined) return; // notifications
  switch (method) {
    case "initialize":
      return reply(id, { protocolVersion: params.protocolVersion ?? "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "commonshell-unreal", version: VERSION }, instructions: INSTRUCTIONS });
    case "ping": return reply(id, {});
    case "tools/list": return reply(id, { tools: TOOLS });
    case "tools/call":
      try {
        return reply(id, await runTool(params.name, params.arguments ?? {}));
      } catch (e) {
        return reply(id, { content: [{ type: "text", text: String(e?.message ?? e) }], isError: true });
      }
    default: return reply(id, undefined, { code: -32601, message: `unknown method ${method}` });
  }
}

async function main() {
  if (arg("--install")) return console.log(`Plugin installed: ${installPlugin(arg("--install")).plugin}`);
  if (arg("--side")) {
    const r = await sideFile(arg("--side"), arg("--test"));
    console.log(JSON.stringify(r, null, 2));
    process.exitCode = r.passed ? 0 : 1;
    return;
  }
  const rl = readline.createInterface({ input: process.stdin });
  rl.on("line", (line) => { let msg; try { msg = JSON.parse(line); } catch { return; } onMessage(msg); });
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((e) => { console.error(e.message); process.exitCode = 1; });
}
