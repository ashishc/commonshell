#!/bin/sh
# Puts the link (the cs-web wasm from the extension) next to the JavaScript
# client, and both into the Python package, so each package works on its own.
# Rebuild the wasm first if crates/cs-web changed (scripts/build-extension.sh).
set -e
LIB=$(cd "$(dirname "$0")/.." && pwd)
PKG="$LIB/../browser-extension/pkg"
[ -f "$PKG/cs_web_bg.wasm" ] || { echo "no wasm at $PKG" >&2; exit 1; }
rm -rf "$LIB/js/pkg" && mkdir -p "$LIB/js/pkg" && cp "$PKG/cs_web.js" "$PKG/cs_web_bg.wasm" "$LIB/js/pkg/"
cp "$LIB/README.md" "$LIB/../../LICENSE" "$LIB/../../NOTICE" "$LIB/js/"
N="$LIB/python/src/commonshell_browser/_node"
rm -rf "$N" && mkdir -p "$N/pkg" && cp "$LIB/js/index.mjs" "$N/" && cp "$LIB/js/pkg/"* "$N/pkg/"
cp "$LIB/README.md" "$LIB/../../LICENSE" "$LIB/../../NOTICE" "$LIB/python/"
# The extension builds the one-file download (bundle.js) from its own copy.
C="$LIB/../browser-extension/client"
mkdir -p "$C" && cp "$LIB/js/index.mjs" "$C/index.mjs" && cp "$LIB/../browser-mcp/server.mjs" "$LIB/../browser-mcp/movie.mjs" "$C/"
echo "built: js/pkg, python/src/commonshell_browser/_node, apps/browser-extension/client"
