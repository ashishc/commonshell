// The sharing switch's order of events; tests/commonshell/team-panel.side clicks it for real.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./TeamPanel.tsx", import.meta.url), "utf8");

test("automatic sharing is turned on only after the person confirms", () => {
  const card = source.slice(source.indexOf("function SharingCard("), source.indexOf("function TeamCard("));
  const [count, ask, stop, on] = ["teams.shareable(", "window.confirm(", "if (!ok) return;", "teams.setAutoShare("].map((s) => card.indexOf(s));
  assert.ok(count > 0 && count < ask && ask < stop && stop < on);
  assert.match(card, /can't be taken back/);
});
