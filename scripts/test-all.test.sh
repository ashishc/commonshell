#!/bin/sh
# Self-test for scripts/test-all.sh: every .side file its harness loop leaves out
# must be run by a script (scripts/test-*.sh) or named in tests/README.md, so no
# suite drops out of CI unnoticed.
set -eu
cd "$(dirname "$0")/.."
pat="$(sed -n 's/^ *\(\*\/pwa-update\.side|.*\)) continue ;;$/\1/p' scripts/test-all.sh)"
[ -n "$pat" ] || { echo "can't find the harness loop's exclusions in scripts/test-all.sh" >&2; exit 1; }
fail=0
for f in tests/commonshell/*.side apps/desktop/tests/*.side; do
  n="$(basename "$f")"
  # shellcheck disable=SC2254
  eval "case \"\$f\" in $pat) ;; *) continue ;; esac"
  if grep -q "$n" tests/README.md; then continue; fi
  case "$n" in site-*.side) s="site-*.side" ;; *) s="$n" ;; esac
  grep -lF "$s" scripts/test-*.sh | grep -qv 'test-all' && continue
  echo "left out of test-all and not run or documented anywhere: $f" >&2
  fail=1
done
[ "$fail" -eq 0 ] && echo "ok   every .side left out of test-all is run by a script or documented"
exit "$fail"
