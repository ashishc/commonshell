// Side-file test for CommonshellUnreal.uplugin.
// Run: node --test apps/unreal-mcp/plugin/CommonshellUnreal/CommonshellUnreal.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const plugin = JSON.parse(fs.readFileSync(new URL("./CommonshellUnreal.uplugin", import.meta.url)));
const pkg = JSON.parse(fs.readFileSync(new URL("../../package.json", import.meta.url)));

test("the plugin has no C++ (no Xcode needed), and turns on the Python it runs on", () => {
  assert.deepEqual(plugin.Modules, []);
  assert.deepEqual(plugin.Plugins.map((p) => p.Name), ["PythonScriptPlugin", "EditorScriptingUtilities"]);
  assert.equal(plugin.CanContainContent, true, "Content/Python is only read with this on");
});

test("the plugin and the npm package have the same version", () => assert.equal(plugin.VersionName, pkg.version));
