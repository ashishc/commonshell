#!/usr/bin/env node
// Writes the latest.json that installed apps read to find a new release.
//
// scripts/release-mac.sh runs it for the universal app (the same archive for both
// architectures) and uploads the result with --upload. By hand, from apps/desktop:
//   node ../../scripts/update-manifest.mjs --version 0.2.0 --base-url https://dl.commonshell.com/updates \
//     --notes "What changed" --arm Commonshell_0.2.0_universal.app.tar.gz \
//     --intel Commonshell_0.2.0_universal.app.tar.gz --out dist-release
// The archive's name is the URL path under --base-url. Upload the archives and latest.json
// there (the release bucket). Never reuse a version number: installed apps compare versions.
// --merge OLD.json keeps the platforms OLD.json already lists for the same version
// (scripts/release-windows.sh adds Windows to the Mac release this way).

import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? args[i + 1] : undefined;
};

const version = opt("version");
const baseUrl = opt("base-url")?.replace(/\/$/, "");
const notes = opt("notes") ?? "";
const arm = opt("arm");
const intel = opt("intel");
const windows = opt("windows"); // the NSIS setup .exe; Tauri's Windows updater runs it
const linux = opt("linux"); // the AppImage; Tauri's Linux updater replaces it
const outDir = opt("out") ?? "dist-release";
const merge = opt("merge");

if (!version || !baseUrl || (!arm && !intel && !windows && !linux)) {
  console.error("usage: --version X --base-url URL (--arm FILE | --intel FILE | --windows FILE | --linux FILE, any mix) [--notes TEXT] [--out DIR]");
  process.exit(1);
}

const platforms = {};
let mergedNotes;
if (merge) {
  const old = JSON.parse(readFileSync(merge, "utf8"));
  if (old.version !== version) {
    console.error(`${merge} is for ${old.version}, not ${version}: release that version for every platform first`);
    process.exit(1);
  }
  Object.assign(platforms, old.platforms);
  mergedNotes = old.notes;
}
for (const [key, file] of [
  ["darwin-aarch64", arm],
  ["darwin-x86_64", intel],
  ["windows-x86_64", windows],
  ["linux-x86_64", linux],
]) {
  if (!file) continue;
  // Tauri writes the signature next to each archive; the app refuses any archive it does not verify.
  const signature = readFileSync(`${file}.sig`, "utf8").trim();
  const name = basename(file);
  platforms[key] = { signature, url: `${baseUrl}/${encodeURIComponent(name)}` };
  mkdirSync(outDir, { recursive: true });
  copyFileSync(file, join(outDir, name));
}

const manifest = { version, notes: notes || mergedNotes || "", pub_date: new Date().toISOString(), platforms };
mkdirSync(outDir, { recursive: true });
writeFileSync(join(outDir, "latest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`wrote ${join(outDir, "latest.json")} for ${version} (${Object.keys(platforms).join(", ")})`);
