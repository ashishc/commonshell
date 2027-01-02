#!/usr/bin/env bash
# Side-file test gate (Commonshell contributor bar, side-file testing NOT spec-first).
# Every source file changed in a PR must have a test file beside it (same
# directory, same base name, e.g. foo.ts -> foo.test.ts / foo.spec.ts, or a
# tests/ file naming the module). Fails (exit 1) if any changed source file
# lacks one. Docs, configs, and the test files themselves are exempt (including
# .side files, any tests/ folder, a crate's src/tests.rs, and the runners scripts/test-*.sh). A Rust
# file with its own #[cfg(test)] module has its tests beside it.
# Usage: bash scripts/check-sidefile-tests.sh [BASE] [HEAD]
set -euo pipefail
BASE="${1:-HEAD~1}"
HEAD="${2:-HEAD}"
CHANGED=$(git diff --name-only --diff-filter=ACMRT "$BASE" "$HEAD" || true)
FAIL=0
for f in $CHANGED; do
  case "$f" in
    *.md|*.yml|*.yaml|*.json|*.toml|*.lock|*.txt|LICENSE*|CHANGELOG*|.github/*|docs/*|skills/*) continue ;;
    *.test.*|*.spec.*|tests/*|*/tests/*|__tests__/*|*/__tests__/*|test_*.py|*_test.go|*.side|scripts/test-*.sh|crates/*/src/tests.rs) continue ;;
  esac
  dir=$(dirname "$f"); base=$(basename "$f"); stem="${base%.*}"
  found=0
  for cand in "$dir/$stem.test."* "$dir/$stem.spec."* "$dir/__tests__/$stem."* "tests/$stem.test."* "tests/$stem.spec."*; do
    [ -e "$cand" ] && found=1 && break
  done
  # Rust keeps unit tests in the file itself: a #[cfg(test)] module counts,
  # also one for some platforms only: #[cfg(all(test, desktop))].
  case "$f" in *.rs) [ -f "$f" ] && grep -qE '#\[cfg\((test|all\(test,[^]]*\))\)\]' "$f" && found=1 ;; esac
  if [ "$found" -eq 0 ]; then
    echo "SIDE-FILE GATE: no test file beside changed source: $f" >&2
    FAIL=1
  fi
done
if [ "$FAIL" -ne 0 ]; then
  echo "Side-file gate FAILED: add a test file beside each changed source file." >&2
  exit 1
fi
echo "Side-file gate passed."
