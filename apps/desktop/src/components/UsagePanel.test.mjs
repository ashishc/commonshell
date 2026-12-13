import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./UsagePanel.tsx", import.meta.url), "utf8");

test("UsagePanel labels tokens saved clearly as an all-time estimate with documented assumptions", () => {
  assert.match(source, /label="Estimated tokens saved"/);
  assert.match(source, /detail=\{`all time · \$\{savedDetail\(t\)\}`\}/);
  assert.match(source, /~3K per memory reuse/);
  assert.match(source, /~2K per \.side test run/);
  assert.match(source, /~1\.5K per\s+lookup answered from memory/);
});

test("UsagePanel renders even without Claude transcripts when estimated savings are non-zero", () => {
  assert.match(source, /if \(data\.days\.length === 0 && data\.total\.saved_est_tokens === 0\)/);
});

test("savedDetail formats memory reuses, .side runs, answered lookups, and warm caches", () => {
  const fnMatch = source.match(/export function savedDetail\(t: Tally\): string \{([\s\S]*?)\n\}/);
  assert.ok(fnMatch, "savedDetail function should exist");
  const savedDetail = new Function("t", fnMatch[1].replace(": string[]", ""));

  assert.equal(
    savedDetail({ memory_reuses: 1746, side_runs: 1093, answered: 2, skipped: 0, warm_hits: 0 }),
    "1,746 memory reuses · 1,093 .side test runs · 2 lookups answered",
  );
  assert.equal(
    savedDetail({ memory_reuses: 1, side_runs: 1, answered: 1, skipped: 0, warm_hits: 1 }),
    "1 memory reuse · 1 .side test run · 1 lookup answered · 1 cache kept warm across a break",
  );
  assert.equal(
    savedDetail({ skipped: 0 }),
    "memory reuses, .side test runs, lookups answered, and warm caches",
  );
});

test("UsagePanel Context per day chart plots estimated tokens saved per day with legend and tooltip", () => {
  assert.match(source, /title="Context & est\. tokens saved per day"/);
  assert.match(source, /primaryLabel="Context"/);
  assert.match(source, /label:\s*"Est\. tokens saved"/);
  assert.match(source, /value:\s*\(d\)\s*=>\s*d\.saved_est_tokens/);
  assert.match(source, /data-testid=\{`\$\{props\.testid\}-legend`\}/);
  assert.match(source, /data-testid=\{`\$\{props\.testid\}-saved`\}/);
  assert.match(source, /data-testid=\{`\$\{props\.testid\}-saved-line`\}/);
  assert.match(source, /data-testid=\{`\$\{props\.testid\}-saved-dot`\}/);
  assert.match(source, /<title>\{tooltipText\}<\/title>/);
  assert.match(source, /\{days\.length > 0 && \(/);
});

test("savedDayDetail reports honest empty label on zero-savings days and breakdown otherwise", () => {
  const detailMatch = source.match(/export function savedDetail\(t: Tally\): string \{([\s\S]*?)\n\}/);
  const dayMatch = source.match(/export function savedDayDetail\(t: Tally\): string \{([\s\S]*?)\n\}/);
  assert.ok(detailMatch && dayMatch, "savedDetail and savedDayDetail should exist");
  const savedDetail = new Function("t", detailMatch[1].replace(": string[]", ""));
  const savedDayDetail = new Function("t", "savedDetail", dayMatch[1]);

  assert.equal(savedDayDetail({ saved_est_tokens: 0 }, savedDetail), "no recorded savings events");
  assert.equal(
    savedDayDetail({ saved_est_tokens: 13_500, memory_reuses: 3, side_runs: 2, answered: 1, skipped: 0, warm_hits: 0 }, savedDetail),
    "3 memory reuses · 2 .side test runs · 1 lookup answered",
  );
});
