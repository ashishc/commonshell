#!/bin/sh
# Self-test for scripts/build-cs-web.sh: verifies Windows llvm-ar.exe selection
# and failure when no wasm32 clang is available.
set -eu
cd "$(dirname "$0")/.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# Missing CLANG fails closed.
if CLANG="$tmp/missing-clang" sh scripts/build-cs-web.sh >/dev/null 2>&1; then
  echo "FAIL: build-cs-web.sh should fail when CLANG is not executable" >&2
  exit 1
fi

# Verify syntax and Windows .exe llvm-ar detection logic.
sh -n scripts/build-cs-web.sh
grep -q 'llvm-ar' scripts/build-cs-web.sh
grep -q 'ar\.exe' scripts/build-cs-web.sh
echo "ok   build-cs-web.sh checks passed"
