#!/bin/sh
# Zip apps/browser-extension for the Chrome Web Store: the files the extension
# loads, and the manifest without its "key" (the store assigns the ID).
#   sh scripts/package-extension.sh   ->  target/commonshell-browser-link-<version>.zip
set -eu
cd "$(dirname "$0")/.."
EXT=apps/browser-extension
[ -f "$EXT/pkg/cs_web_bg.wasm" ] || sh scripts/build-extension.sh
VERSION=$(node -p "require('./$EXT/manifest.json').version")
OUT="$PWD/target/commonshell-browser-link-$VERSION.zip"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
cp -R "$EXT/icons" "$EXT/pkg" "$STAGE/"
mkdir -p "$STAGE/client"
cp "$EXT/client/index.mjs" "$EXT/client/movie.mjs" "$EXT/client/server.mjs" "$STAGE/client/"
cp "$EXT"/*.html "$EXT"/*.js "$EXT"/*.css "$STAGE/"
node -e "const m=require('./$EXT/manifest.json'); delete m.key; require('fs').writeFileSync('$STAGE/manifest.json', JSON.stringify(m, null, 2)+'\n')"
mkdir -p target && rm -f "$OUT"
(cd "$STAGE" && zip -qr -X "$OUT" .)
echo "$OUT"
unzip -l "$OUT" | tail -n +4 | sed '$d' | sed '$d' | awk '{print "  " $4}'
