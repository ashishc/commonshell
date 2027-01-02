// The panel reads the list again when sessions change; tests/sessions-panel-reload.side does it for real.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./SessionsPanel.tsx", import.meta.url), "utf8");

test("the Sessions panel reads history again on sessions_changed", () => {
  const panel = source.slice(source.indexOf("export function SessionsPanel("));
  assert.match(panel, /onSessionEvent\(\(e\) => e\.type === "sessions_changed" && setChanged/);
  assert.match(panel, /useHistory\(\[changed\]\)/);
});
