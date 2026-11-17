#!/usr/bin/env node
// Writes the latest.json that installed apps read to find a new release.
//
// Build each Mac architecture with the release key set (see apps/desktop/src-tauri/tauri.conf.json):
//   TAURI_SIGNING_PRIVATE_KEY_PATH=~/.tauri/pathfinder-updater.key npx tauri build --target aarch64-apple-darwin
//   TAURI_SIGNING_PRIVATE_KEY_PATH=~/.tauri/pathfinder-updater.key npx tauri build --target x86_64-apple-darwin
// Then, from apps/desktop:
//   node ../../scripts/update-manifest.mjs --version 0.2.0 --base-url https://updates.commonshell.com/pathfinder \
//     --notes "What changed" --arm target/aarch64-apple-darwin/release/bundle/macos/Commonshell.app.tar.gz \
//     --intel target/x86_64-apple-darwin/release/bundle/macos/Commonshell.app.tar.gz --out dist-release
// The archive's name is the URL path under --base-url. Upload the archives and latest.json
// there (the release bucket). Never reuse a version number: installed apps compare versions.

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
const outDir = opt("out") ?? "dist-release";

if (!version || !baseUrl || (!arm && !intel)) {
  console.error("usage: --version X --base-url URL (--arm FILE | --intel FILE | both) [--notes TEXT] [--out DIR]");
  process.exit(1);
}

const platforms = {};
for (const [key, file] of [
  ["darwin-aarch64", arm],
  ["darwin-x86_64", intel],
]) {
  if (!file) continue;
  // Tauri writes the signature next to each archive; the app refuses any archive it does not verify.
  const signature = readFileSync(`${file}.sig`, "utf8").trim();
  const name = basename(file);
  platforms[key] = { signature, url: `${baseUrl}/${encodeURIComponent(name)}` };
  mkdirSync(outDir, { recursive: true });
  copyFileSync(file, join(outDir, name));
}

const manifest = { version, notes, pub_date: new Date().toISOString(), platforms };
mkdirSync(outDir, { recursive: true });
writeFileSync(join(outDir, "latest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`wrote ${join(outDir, "latest.json")} for ${version} (${Object.keys(platforms).join(", ")})`);
