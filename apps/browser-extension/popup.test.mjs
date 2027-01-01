// Side-file test for popup.js and popup.html (plus manifest.json Chrome Web Store checks).
// Run: node --test apps/browser-extension/popup.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DIR = path.dirname(fileURLToPath(import.meta.url));
const manifest = JSON.parse(fs.readFileSync(path.join(DIR, "manifest.json"), "utf8"));
const popupJs = fs.readFileSync(path.join(DIR, "popup.js"), "utf8");
const popupHtml = fs.readFileSync(path.join(DIR, "popup.html"), "utf8");

function pngSize(filePath) {
  const buf = fs.readFileSync(filePath);
  assert.equal(buf.subarray(0, 8).toString("hex"), "89504e470d0a1a0a", `${filePath} is PNG`);
  return [buf.readUInt32BE(16), buf.readUInt32BE(20)];
}

test("commands have their own tab, hidden until one has run", () => {
  assert.match(popupHtml, /id="tab-commands"[^>]*aria-controls="pane-commands" hidden>/);
  const pane = popupHtml.slice(popupHtml.indexOf('id="pane-commands"'), popupHtml.indexOf('id="pane-about"'));
  const connect = popupHtml.slice(popupHtml.indexOf('id="pane-connect"'), popupHtml.indexOf('id="pane-commands"'));
  for (const id of ["side-steps", "tried-steps", "tried-copy", "tried-clear"]) {
    assert.ok(pane.includes(`id="${id}"`) && !connect.includes(`id="${id}"`), `${id} is in Commands only`);
  }
  assert.match(popupJs, /\$\("tab-commands"\)\.hidden = !n/);
});

test("manifest meets Chrome Web Store requirements", () => {
  assert.equal(manifest.manifest_version, 3);
  assert.equal(manifest.name, "Commonshell Browser Link");
  assert.ok(manifest.name.length <= 75, "name <= 75 chars");
  assert.ok(manifest.description.length > 0 && manifest.description.length <= 132,
    `manifest description must be <= 132 chars (got ${manifest.description.length})`);
  assert.match(manifest.version, /^\d+\.\d+\.\d+$/);
  assert.deepEqual(manifest.permissions, ["debugger", "tabs", "storage", "alarms"]);
  assert.equal(manifest.host_permissions, undefined, "no broad host permissions");
  assert.equal(manifest.content_scripts, undefined, "no content scripts");
  const csp = manifest.content_security_policy?.extension_pages ?? "";
  assert.ok(!csp.includes("'unsafe-eval'") && !csp.includes("http:") && !csp.includes("https:"),
    "CSP allows no remote scripts or unsafe-eval");
  for (const [size, rel] of Object.entries(manifest.icons)) {
    const n = Number(size);
    const full = path.join(DIR, rel);
    assert.ok(fs.existsSync(full), `icon ${rel} exists`);
    assert.deepEqual(pngSize(full), [n, n], `icon ${rel} is ${n}x${n}`);
  }
  assert.ok(manifest.icons["128"], "has 128x128 icon for Chrome Web Store");
});

test("popup.js has no undefined renderRelay call and valid syntax", () => {
  assert.ok(!/\brenderRelay\b/.test(popupJs), "removed undefined renderRelay call");
  // Every element id referenced by $("...") in popup.js exists in popup.html.
  for (const [, id] of popupJs.matchAll(/\$\("([^"]+)"\)/g)) {
    assert.ok(popupHtml.includes(`id="${id}"`), `popup.html has element #${id}`);
  }
});

test("popup.html links to the Browser Link privacy policy and states usage sharing is off by default", () => {
  const privacyUrl = "https://commonshell.com/browser-link/privacy/";
  assert.ok(popupHtml.includes(`href="${privacyUrl}"`), "popup links to privacy policy");
  assert.match(popupHtml, /Off unless you tick it/i);
  assert.match(popupHtml, /off by default/i);
});
