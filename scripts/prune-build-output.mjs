#!/usr/bin/env node
// Before a build on the Mac: delete stale Cargo build output (target/ folders) so
// the disk doesn't fill up with old builds from finished agent tasks and old checkouts.
// Runs from apps/desktop's `npm run build`, which every `tauri build` runs first
// (beforeBuildCommand), so it covers release-mac.sh and the debug rebuilds alike.
//
// It deletes a folder only if ALL of these hold; if anything can't be checked, it skips:
//   - it is a real folder (not a symlink) named `target`, next to a Cargo.toml;
//   - Cargo made it: it holds Cargo's CACHEDIR.TAG or .rustc_info.json;
//   - git, asked in the folder above, says nothing in it is tracked;
//   - nothing in its top three levels changed in the last CS_PRUNE_DAYS days (3);
//   - no running program and no app linked from /Applications lives inside it.
// It never deletes anything else: no sources, no .git, no dist, no node_modules.
// The project being built gets the same rule, so a target/ in use keeps its cache
// (no `cargo clean`: that would make every build start from scratch).
//
// Where it looks (folders at most 4 levels down): ~/.commonshell/agents/work, ~/code
// and this checkout; CS_PRUNE_ROOTS (colon-separated) replaces that list.
//   CS_PRUNE=0       turn it off
//   --dry-run        (or CS_PRUNE_DRY_RUN=1) list what would go, delete nothing
// Only on macOS outside CI: GitHub runners start with an empty disk each time.
// It never fails the build: any error is printed and the build goes on.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const CARGO_TAG = "Signature: 8a477f597d28d172789f06886806bc55";
const DAY = 24 * 60 * 60 * 1000;
const SKIP_DIRS = new Set([".git", "node_modules"]);

const log = (msg) => console.log(`[prune-build-output] ${msg}`);

function freeBytes(dir) {
  try {
    const s = fs.statfsSync(dir);
    return s.bavail * s.bsize;
  } catch {
    return null;
  }
}
const gb = (n) => `${(n / 1e9).toFixed(1)} GB`;

// Folders named target, up to `depth` levels below root, without going into them.
function findTargets(root, depth, out) {
  let entries;
  try {
    entries = fs.readdirSync(root, { withFileTypes: true });
  } catch {
    return;
  }
  for (const e of entries) {
    if (!e.isDirectory() || SKIP_DIRS.has(e.name)) continue; // isDirectory is false for symlinks
    const p = path.join(root, e.name);
    if (e.name === "target") out.add(p);
    else if (depth > 1) findTargets(p, depth - 1, out);
  }
}

// Newest change time in the top levels of dir (Cargo touches these on every build).
function newestChange(dir, depth) {
  let newest = fs.lstatSync(dir).mtimeMs;
  if (depth === 0) return newest;
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    const t = e.isDirectory() ? newestChange(p, depth - 1) : fs.lstatSync(p).mtimeMs;
    if (t > newest) newest = t;
  }
  return newest;
}

// Real paths that must stay: running programs and apps linked from /Applications.
// Throws if the process list can't be read, so the caller deletes nothing.
function inUsePaths() {
  const paths = execFileSync("ps", ["-axww", "-o", "comm="], { encoding: "utf8" })
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l.startsWith("/"))
    .map((l) => path.resolve(l));
  for (const apps of ["/Applications", path.join(os.homedir(), "Applications")]) {
    let names = [];
    try {
      names = fs.readdirSync(apps);
    } catch {
      continue;
    }
    for (const n of names) {
      try {
        paths.push(fs.realpathSync(path.join(apps, n)));
      } catch {}
    }
  }
  return paths;
}

// Why dir must stay, or null if it is stale Cargo output that is safe to delete.
function keepReason(dir, inUse, cutoff) {
  const st = fs.lstatSync(dir);
  if (st.isSymbolicLink() || !st.isDirectory()) return "not a real folder";
  const parent = path.dirname(dir);
  if (!fs.existsSync(path.join(parent, "Cargo.toml"))) return "no Cargo.toml next to it";
  let tag = "";
  try {
    tag = fs.readFileSync(path.join(dir, "CACHEDIR.TAG"), "utf8");
  } catch {}
  if (!tag.startsWith(CARGO_TAG) && !fs.existsSync(path.join(dir, ".rustc_info.json")))
    return "no Cargo marker (CACHEDIR.TAG or .rustc_info.json)";
  let tracked;
  try {
    tracked = execFileSync("git", ["-C", parent, "ls-files", "--", "target"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
  } catch {
    return "git can't say whether it holds tracked files";
  }
  if (tracked.trim()) return "git tracks files in it";
  const real = fs.realpathSync(dir) + path.sep;
  const used = inUse.find((p) => p.startsWith(real));
  if (used) return `in use (${used})`;
  const newest = newestChange(dir, 3);
  if (newest > cutoff) return `built ${((Date.now() - newest) / DAY).toFixed(1)} days ago`;
  return null;
}

function main() {
  if (process.env.CS_PRUNE === "0") return log("off (CS_PRUNE=0)");
  if (process.platform !== "darwin" || process.env.CI) return;
  const dryRun = process.argv.includes("--dry-run") || process.env.CS_PRUNE_DRY_RUN === "1";
  const days = Number(process.env.CS_PRUNE_DAYS || 3);
  if (!(days >= 1)) return log(`skipped: CS_PRUNE_DAYS must be at least 1 (got ${process.env.CS_PRUNE_DAYS})`);
  const cutoff = Date.now() - days * DAY;

  const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const home = os.homedir();
  const roots = process.env.CS_PRUNE_ROOTS
    ? process.env.CS_PRUNE_ROOTS.split(":").filter(Boolean)
    : [path.join(home, ".commonshell", "agents", "work"), path.join(home, "code"), repo];

  let inUse;
  try {
    inUse = inUsePaths();
  } catch (e) {
    return log(`skipped: can't list running programs (${e.message})`);
  }

  const targets = new Set();
  for (const r of roots) findTargets(path.resolve(r), 4, targets);

  const before = freeBytes(home);
  let removed = 0;
  for (const dir of [...targets].sort()) {
    let why;
    try {
      why = keepReason(dir, inUse, cutoff);
    } catch (e) {
      why = `couldn't check (${e.message})`;
    }
    if (why) {
      log(`keep    ${dir}: ${why}`);
      continue;
    }
    if (dryRun) {
      log(`would delete ${dir}`);
      continue;
    }
    try {
      fs.rmSync(dir, { recursive: true });
      removed++;
      log(`deleted ${dir}`);
    } catch (e) {
      log(`couldn't delete ${dir}: ${e.message}`);
    }
  }
  const after = freeBytes(home);
  const freed = before != null && after != null ? `, freed ${gb(Math.max(0, after - before))}` : "";
  log(`${dryRun ? "dry run" : `deleted ${removed} stale target/ folder(s)`}${freed}; ${after != null ? gb(after) : "?"} free`);
}

try {
  main();
} catch (e) {
  log(`skipped: ${e.message}`);
}
