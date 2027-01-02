#!/bin/sh
# Side-file test for .gitignore: what scripts/build.sh makes stays out of git.
set -eu
cd "$(dirname "$0")"
for f in js/pkg/cs_web.js js/LICENSE js/NOTICE python/LICENSE python/src/commonshell_browser/_node/index.mjs python/dist/x.whl; do
  git check-ignore -q "$f" || { echo "not ignored: $f" >&2; exit 1; }
done
! git check-ignore -q js/index.mjs
echo ".test.sh passed"
