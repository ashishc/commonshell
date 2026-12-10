#!/usr/bin/env node
// Writes downloads.json, the pointer the download page reads to find the latest installers,
// and stages a copy of each installer under a stable "latest" name.
//
// The release workflow (.github/workflows/release.yml) runs it after the UI tests pass and
// every platform is built, then uploads, in this order: the versioned installers, the
// latest/ copies, and downloads.json last, so downloads.json never names a file that
// isn't there yet. By hand:
//   node scripts/downloads-manifest.mjs --version 0.2.0 --base-url https://dl.commonshell.com \
//     --mac Commonshell_0.2.0_universal.dmg --windows Commonshell_0.2.0_x64-setup.exe \
//     --linux Commonshell_0.2.0_amd64.AppImage --out dist-downloads
//
// Layout it writes under --out, which mirrors the bucket:
//   mac/<file>, windows/<file>, linux/<file>   the versioned installers
//   latest/<stable name>                       the same bytes under a name that never changes
//   downloads.json                             version, and per platform url, latest_url, sha256, size
//
// --latest-base-url URL switches to the flat layout of a GitHub Release, where every file
// sits side by side: url is <base-url>/<file> (the tag's download folder), latest_url is
// <latest-base-url>/<stable name> (releases/latest/download, which follows the newest
// release), and --out holds the stable-named copies and downloads.json only (the versioned
// installers are attached as they are).

import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

// Platform key -> bucket folder and the stable name of its installer under latest/.
export const PLATFORMS = {
  "darwin-universal": { dir: "mac", latest: "Commonshell_universal.dmg" },
  "windows-x86_64": { dir: "windows", latest: "Commonshell_x64-setup.exe" },
  "linux-x86_64": { dir: "linux", latest: "Commonshell_amd64.AppImage" },
};

export function buildManifest({ version, baseUrl, latestBaseUrl, files, outDir, now = new Date() }) {
  if (!version || !baseUrl) throw new Error("version and base URL are required");
  if (!/^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$/.test(version)) throw new Error(`not a version: ${version}`);
  const base = baseUrl.replace(/\/$/, "");
  const flat = Boolean(latestBaseUrl);
  const latestBase = flat ? latestBaseUrl.replace(/\/$/, "") : `${base}/latest`;
  const platforms = {};
  for (const [key, file] of Object.entries(files)) {
    if (!file) continue;
    const p = PLATFORMS[key];
    if (!p) throw new Error(`unknown platform ${key}`);
    const name = basename(file);
    if (!name.includes(version)) throw new Error(`${name} is not named for version ${version}`);
    const bytes = readFileSync(file);
    platforms[key] = {
      file: name,
      url: flat ? `${base}/${encodeURIComponent(name)}` : `${base}/${p.dir}/${encodeURIComponent(name)}`,
      latest_url: `${latestBase}/${p.latest}`,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      size: statSync(file).size,
    };
    if (outDir && flat) {
      mkdirSync(outDir, { recursive: true });
      copyFileSync(file, join(outDir, p.latest));
    } else if (outDir) {
      mkdirSync(join(outDir, p.dir), { recursive: true });
      mkdirSync(join(outDir, "latest"), { recursive: true });
      copyFileSync(file, join(outDir, p.dir, name));
      copyFileSync(file, join(outDir, "latest", p.latest));
    }
  }
  if (Object.keys(platforms).length === 0) throw new Error("no installers given");
  const manifest = { version, pub_date: now.toISOString(), platforms };
  if (outDir) {
    mkdirSync(outDir, { recursive: true });
    writeFileSync(join(outDir, "downloads.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  }
  return manifest;
}

function main(args) {
  const opt = (name) => {
    const i = args.indexOf(`--${name}`);
    return i >= 0 ? args[i + 1] : undefined;
  };
  const outDir = opt("out") ?? "dist-downloads";
  try {
    const m = buildManifest({
      version: opt("version"),
      baseUrl: opt("base-url"),
      latestBaseUrl: opt("latest-base-url"),
      files: { "darwin-universal": opt("mac"), "windows-x86_64": opt("windows"), "linux-x86_64": opt("linux") },
      outDir,
    });
    console.log(`wrote ${join(outDir, "downloads.json")} for ${m.version} (${Object.keys(m.platforms).join(", ")})`);
  } catch (e) {
    console.error(`${e.message}\nusage: --version X --base-url URL [--latest-base-url URL] (--mac DMG | --windows EXE | --linux APPIMAGE, any mix) [--out DIR]`);
    process.exit(1);
  }
}

if (import.meta.url === `file://${process.argv[1]}`) main(process.argv.slice(2));
