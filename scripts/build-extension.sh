#!/bin/sh
# Builds the browser extension's link to paired Macs (crates/cs-web, the same
# wasm the phone web app uses) into apps/browser-extension/pkg (not committed).
# Needs what scripts/build-cs-web.sh needs.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
sh "$root/scripts/build-cs-web.sh"
mkdir -p "$root/apps/browser-extension/pkg"
cp "$root/apps/desktop/src/pwa/pkg/cs_web.js" "$root/apps/desktop/src/pwa/pkg/cs_web_bg.wasm" "$root/apps/browser-extension/pkg/"
echo "built apps/browser-extension/pkg"
