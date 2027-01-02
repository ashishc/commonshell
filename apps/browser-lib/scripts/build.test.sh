#!/bin/sh
# Side-file test for scripts/build.sh, run on a copy so the checkout isn't touched.
set -eu
root="$(cd "$(dirname "$0")/../../.." && pwd)"
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/apps/browser-extension"
cp "$root/LICENSE" "$root/NOTICE" "$t/"
cp -R "$root/apps/browser-lib" "$root/apps/browser-mcp" "$t/apps/"
cp -R "$root/apps/browser-extension/pkg" "$t/apps/browser-extension/"
sh "$t/apps/browser-lib/scripts/build.sh" >/dev/null
for f in browser-lib/js/pkg/cs_web_bg.wasm browser-lib/js/LICENSE \
  browser-lib/python/src/commonshell_browser/_node/index.mjs \
  browser-lib/python/src/commonshell_browser/_node/pkg/cs_web_bg.wasm; do
  [ -s "$t/apps/$f" ] || { echo "not built: $f" >&2; exit 1; }
done
# The extension's committed copies are what the build makes.
for f in index.mjs server.mjs movie.mjs; do
  cmp "$t/apps/browser-extension/client/$f" "$root/apps/browser-extension/client/$f"
done
echo "build.test.sh passed"
