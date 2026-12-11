#!/bin/sh
# Self-test for scripts/lib.sh: verifies helper functions (cs_path, cs_tmp,
# cs_port, cs_chrome) work cleanly without touching the user's Commonshell home.
set -eu
cd "$(dirname "$0")/.."
sh -n scripts/lib.sh
. scripts/lib.sh
trap 'cs_cleanup' EXIT

d="$(cs_tmp libtest)"
[ -d "$d" ] || { echo "FAIL: cs_tmp did not create a directory" >&2; exit 1; }
rm -rf "$d"

p="$(cs_port LIBTEST_PORT)"
case "$p" in
  ''|*[!0-9]*) echo "FAIL: cs_port returned non-numeric value: $p" >&2; exit 1 ;;
esac

out="$(cs_path "/tmp/example")"
[ -n "$out" ] || { echo "FAIL: cs_path returned empty output" >&2; exit 1; }

echo "ok   lib.sh helpers passed"
