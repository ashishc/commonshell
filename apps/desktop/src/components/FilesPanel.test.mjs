import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./FilesPanel.tsx", import.meta.url), "utf8");

test("FilesPanel keeps the search mode only when it is picked, never on mount", () => {
  // A mount effect wrote the stored value back after localStorage.clear(),
  // which made files-touched FT-5 search contents instead of names.
  assert.doesNotMatch(source, /useEffect\(\(\) => keep\("cs\.files\.contents"/);
  assert.match(source, /setContents\(c\);\s*\n\s*keep\("cs\.files\.contents", c\);/);
  assert.match(source, /onClick=\{\(\) => pickContents\(c\)\}/);
});
