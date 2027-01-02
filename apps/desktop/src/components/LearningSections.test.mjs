import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./LearningSections.tsx", import.meta.url), "utf8");

test("compactCommand collapses multi-line commands into a single scannable line", () => {
  const match = source.match(/export function compactCommand\(command: string\): string \{([\s\S]*?)\n\}/);
  assert.ok(match, "compactCommand should exist");
  const compactCommand = new Function("command", match[1]);

  assert.equal(
    compactCommand('  export PATH="$HOME/.cargo/bin:$PATH"\ncd /Users/me/work\n  cargo test --locked  '),
    'export PATH="$HOME/.cargo/bin:$PATH" cd /Users/me/work cargo test --locked',
  );
  assert.equal(compactCommand("   "), "");
});

test("isDuplicateVerify detects when verify repeats the final step", () => {
  const match = source.match(/export function isDuplicateVerify\(steps: string\[\], verify\?: string \| null\): boolean \{([\s\S]*?)\n\}/);
  assert.ok(match, "isDuplicateVerify should exist");
  const isDuplicateVerify = new Function("steps", "verify", match[1]);

  assert.equal(isDuplicateVerify(["APP_ENV=test make test"], "APP_ENV=test make test"), true);
  assert.equal(isDuplicateVerify(["cd repo", "  cargo test  "], "cargo test"), true);
  assert.equal(isDuplicateVerify(["cargo build"], "cargo test"), false);
  assert.equal(isDuplicateVerify(["cargo build"], null), false);
  assert.equal(isDuplicateVerify([], "cargo test"), false);
});

test("ProceduresCard caps long lists on both desktop and phone and uses expandable diff rows", () => {
  assert.match(source, /const LIST_PREVIEW = 4;/);
  assert.doesNotMatch(source, /PHONE_LIST_LIMIT/);
  assert.match(source, /data-testid="knowledge-procedure-toggle"/);
  assert.match(source, /data-testid="knowledge-procedure-details"/);
  assert.match(source, /data-testid="knowledge-procedure-failed"/);
  assert.match(source, /data-testid="knowledge-procedure-verify"/);
  assert.match(source, /data-testid="knowledge-procedure-copy"/);
  assert.match(source, /data-testid="knowledge-procedures-collapse-all"/);
  assert.match(source, /whitespace-pre-wrap \[overflow-wrap:anywhere\]/);
});
