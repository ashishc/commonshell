#!/usr/bin/env bash
# Test for scripts/check-sidefile-tests.sh, run in a throwaway git repo.
# 1) a changed source file with no test beside it -> gate exits 1
# 2) the same change with a test file beside it   -> gate exits 0
# 3) a docs-only change                           -> gate exits 0
# 5) Rust: a .rs with its own #[cfg(test)] module -> 0; without one -> 1
# 6) Rust: a test module file (src/tests.rs, src/x_tests.rs) alone -> 0
# 4) a test-only change (a .side in a nested tests/ folder, a scripts/test-*.sh runner) -> exits 0
# Usage: bash scripts/check-sidefile-tests.test.sh
set -u
gate="$(cd "$(dirname "$0")" && pwd)/check-sidefile-tests.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
git init -q
git config user.email test@example.invalid
git config user.name test
echo seed > README.md && git add . && git commit -qm seed

fails=0
expect() { # expect <code> <name>
  bash "$gate" HEAD~1 HEAD >/dev/null 2>&1; got=$?
  if [ "$got" -eq "$1" ]; then echo "ok   $2 (exit $got)"; else echo "FAIL $2: want exit $1, got $got"; fails=1; fi
}

mkdir -p src && echo 'export const a = 1' > src/foo.ts && git add . && git commit -qm "source only"
expect 1 "changed source without a side-file test"

echo 'test("a", () => {})' > src/foo.test.ts && echo 'export const a = 2' > src/foo.ts && git add . && git commit -qm "source + test"
expect 0 "changed source with a side-file test"

echo more >> README.md && git add . && git commit -qm docs
expect 0 "docs-only change"

mkdir -p apps/x/tests scripts && echo '{}' > apps/x/tests/a.side && echo 'echo run' > scripts/test-a-ui.sh && git add . && git commit -qm tests
expect 0 "test-only change in a nested tests/ folder and a test runner"

mkdir -p crates/x/src && printf 'pub fn a() {}\n' > crates/x/src/a.rs && git add . && git commit -qm "rust, no tests"
expect 1 "Rust source without a #[cfg(test)] module"
printf 'pub fn a() {}\n#[cfg(test)]\nmod tests {}\n' > crates/x/src/a.rs && git add . && git commit -qm "rust with tests"
expect 0 "Rust source with its own #[cfg(test)] module"

printf '#[test]\nfn t() {}\n' > crates/x/src/tests.rs && printf '#[test]\nfn u() {}\n' > crates/x/src/acp_tests.rs && git add . && git commit -qm "rust test modules"
expect 0 "Rust test module files (tests.rs, *_tests.rs)"

exit $fails
