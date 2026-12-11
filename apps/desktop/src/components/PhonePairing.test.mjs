import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./PhonePairing.tsx", import.meta.url), "utf8");

test("PhonePairing keeps phone-web-save visible and disabled while saving", () => {
  assert.match(source, /const \[savingWeb, setSavingWeb\] = useState\(false\);/);
  assert.match(source, /await props\.onWebUrl\(/);
  assert.match(source, /\{\(savingWeb \|\| web\.trim\(\) !== props\.webUrl\) && \(/);
  assert.match(source, /data-testid="phone-web-save"/);
  assert.match(source, /disabled=\{savingWeb\}/);
});
