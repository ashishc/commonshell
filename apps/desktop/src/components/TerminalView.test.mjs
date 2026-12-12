import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");

// The end-to-end check is case 11 of apps/desktop/tests/home-folder.side (frames made late).
test("TerminalView's deferred focus leaves the focus in the tab's own card", () => {
  const frame = source.match(/const frame = requestAnimationFrame\(\(\) => \{\s*t\.fit\(\);([\s\S]*?)\}\);\s*return \(\) => cancelAnimationFrame\(frame\);\s*\}, \[active, session\.mode\]\);/);
  assert.ok(frame, "the active-tab focus effect is there");
  const body = frame[1];
  assert.match(body, /rootRef\.current\?\.contains\(focused\) && !hostRef\.current\?\.contains\(focused\)\) return;/);
  assert.ok(body.indexOf("return;") < body.indexOf("t.term.focus()"), "the check runs before the terminal takes the focus");
  assert.match(source, /<div ref=\{rootRef\} className="flex h-full min-h-0 flex-col bg-surface">/);
});
