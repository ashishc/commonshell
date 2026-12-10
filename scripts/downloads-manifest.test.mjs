// node --test scripts/downloads-manifest.test.mjs
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildManifest } from "./downloads-manifest.mjs";

const SCRIPT = fileURLToPath(new URL("./downloads-manifest.mjs", import.meta.url));

function fixture(name, body) {
  const dir = mkdtempSync(join(tmpdir(), "dlm-in-"));
  const f = join(dir, name);
  writeFileSync(f, body);
  return f;
}

test("lists each platform with versioned and stable URLs, hash and size", () => {
  const mac = fixture("Commonshell_0.2.0_universal.dmg", "mac-bytes");
  const win = fixture("Commonshell_0.2.0_x64-setup.exe", "win-bytes!");
  const out = mkdtempSync(join(tmpdir(), "dlm-out-"));
  const m = buildManifest({
    version: "0.2.0",
    baseUrl: "https://dl.example.com/",
    files: { "darwin-universal": mac, "windows-x86_64": win },
    outDir: out,
    now: new Date("2026-12-09T00:00:00Z"),
  });
  assert.equal(m.version, "0.2.0");
  assert.equal(m.pub_date, "2026-12-09T00:00:00.000Z");
  assert.deepEqual(Object.keys(m.platforms), ["darwin-universal", "windows-x86_64"]);
  const d = m.platforms["darwin-universal"];
  assert.equal(d.url, "https://dl.example.com/mac/Commonshell_0.2.0_universal.dmg");
  assert.equal(d.latest_url, "https://dl.example.com/latest/Commonshell_universal.dmg");
  assert.equal(d.sha256, createHash("sha256").update("mac-bytes").digest("hex"));
  assert.equal(d.size, 9);
  assert.equal(m.platforms["windows-x86_64"].latest_url, "https://dl.example.com/latest/Commonshell_x64-setup.exe");
  // The staged layout mirrors the bucket, and the file on disk equals what was returned.
  assert.equal(readFileSync(join(out, "latest", "Commonshell_universal.dmg"), "utf8"), "mac-bytes");
  assert.equal(readFileSync(join(out, "mac", "Commonshell_0.2.0_universal.dmg"), "utf8"), "mac-bytes");
  assert.deepEqual(JSON.parse(readFileSync(join(out, "downloads.json"), "utf8")), m);
});

test("refuses an installer named for another version", () => {
  const mac = fixture("Commonshell_0.1.9_universal.dmg", "x");
  assert.throws(
    () => buildManifest({ version: "0.2.0", baseUrl: "https://dl.example.com", files: { "darwin-universal": mac } }),
    /not named for version 0.2.0/,
  );
});

test("refuses a bad version, no installers, or an unknown platform", () => {
  assert.throws(() => buildManifest({ version: "latest", baseUrl: "https://x", files: {} }), /not a version/);
  assert.throws(() => buildManifest({ version: "0.2.0", baseUrl: "https://x", files: {} }), /no installers/);
  const f = fixture("Commonshell_0.2.0.zip", "x");
  assert.throws(() => buildManifest({ version: "0.2.0", baseUrl: "https://x", files: { amiga: f } }), /unknown platform/);
});

test("CLI fails without writing downloads.json when an input is missing", () => {
  const out = mkdtempSync(join(tmpdir(), "dlm-out-"));
  assert.throws(() =>
    execFileSync("node", [SCRIPT, "--version", "0.2.0", "--base-url", "https://x", "--mac", "/nonexistent/Commonshell_0.2.0_universal.dmg", "--out", out], { stdio: "pipe" }),
  );
  assert.equal(existsSync(join(out, "downloads.json")), false);
});

test("CLI writes downloads.json", () => {
  const lin = fixture("Commonshell_0.2.0_amd64.AppImage", "linux");
  const out = mkdtempSync(join(tmpdir(), "dlm-out-"));
  execFileSync("node", [SCRIPT, "--version", "0.2.0", "--base-url", "https://dl.example.com", "--linux", lin, "--out", out], { stdio: "pipe" });
  const m = JSON.parse(readFileSync(join(out, "downloads.json"), "utf8"));
  assert.equal(m.platforms["linux-x86_64"].latest_url, "https://dl.example.com/latest/Commonshell_amd64.AppImage");
});

test("flat GitHub Release layout: tag URL, releases/latest URL, stable-named copies only", () => {
  const lin = fixture("Commonshell_0.2.0_amd64.AppImage", "linux-bytes");
  const out = mkdtempSync(join(tmpdir(), "dlm-out-"));
  const m = buildManifest({
    version: "0.2.0",
    baseUrl: "https://github.com/o/r/releases/download/v0.2.0/",
    latestBaseUrl: "https://github.com/o/r/releases/latest/download",
    files: { "linux-x86_64": lin },
    outDir: out,
  });
  const l = m.platforms["linux-x86_64"];
  assert.equal(l.url, "https://github.com/o/r/releases/download/v0.2.0/Commonshell_0.2.0_amd64.AppImage");
  assert.equal(l.latest_url, "https://github.com/o/r/releases/latest/download/Commonshell_amd64.AppImage");
  assert.equal(readFileSync(join(out, "Commonshell_amd64.AppImage"), "utf8"), "linux-bytes");
  assert.equal(existsSync(join(out, "linux")), false);
  assert.equal(existsSync(join(out, "latest")), false);
  assert.deepEqual(JSON.parse(readFileSync(join(out, "downloads.json"), "utf8")), m);
});
