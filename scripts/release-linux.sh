#!/bin/sh
# Build the Commonshell Linux installers on a Linux machine: a .deb and an AppImage
# for this machine's architecture (x86_64 or aarch64). Nothing is uploaded.
#   scripts/release-linux.sh
# Needs Rust, Node 20+ and the Tauri libraries (Ubuntu 22.04 or later):
#   sudo apt-get install libwebkit2gtk-4.1-dev build-essential curl wget file \
#     libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
# The AppImage is signed for the in-app updater only when the updater key is present
# (TAURI_SIGNING_PRIVATE_KEY, or ~/.tauri/commonshell-updater.key); without it the
# installers are built and the update signature is skipped.
set -eu

[ "$(uname -s)" = Linux ] || { echo "Run this on Linux (scripts/release-mac.sh builds the Mac app)." >&2; exit 1; }
ROOT=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$HOME/.cargo/bin:$PATH"
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  for key in "$HOME/.tauri/commonshell-updater.key" "$HOME/.tauri/commonshell-updater.key"; do
    if [ -f "$key" ]; then
      # The key itself, not its path: Tauri reads this variable as the key's text.
      TAURI_SIGNING_PRIVATE_KEY=$(cat "$key")
      export TAURI_SIGNING_PRIVATE_KEY
      export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
      break
    fi
  done
fi
# Without the key, tauri build would fail at the very end signing the update.
EXTRA=""
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  echo "No updater key: building the installers without the update signature."
  EXTRA='{"bundle":{"createUpdaterArtifacts":false}}'
fi

for lib in webkit2gtk-4.1 gtk+-3.0 ayatana-appindicator3-0.1 librsvg-2.0; do
  pkg-config --exists "$lib" || { echo "Missing the $lib development files (see the apt-get line at the top)." >&2; exit 1; }
done

VERSION=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$ROOT/apps/desktop/src-tauri/tauri.conf.json")
OUT="$ROOT/target/release/bundle"

cd "$ROOT/apps/desktop"
[ -d node_modules ] || npm ci
if [ -n "$EXTRA" ]; then
  npx tauri build --bundles deb,appimage --config "$EXTRA"
else
  npx tauri build --bundles deb,appimage
fi

DEB=$(ls "$OUT"/deb/Commonshell_"${VERSION}"_*.deb | head -n 1)
APPIMAGE=$(ls "$OUT"/appimage/Commonshell_"${VERSION}"_*.AppImage | head -n 1)
# What the package needs from the system, and the cs launcher inside it.
dpkg-deb --field "$DEB" Package Version Architecture Depends Recommends
# (grep reads it all: -q would close the pipe early and dpkg-deb report it.)
dpkg-deb --contents "$DEB" | grep 'usr/lib/Commonshell/bin/cs$' >/dev/null ||
  { echo "The .deb has no usr/lib/Commonshell/bin/cs launcher." >&2; exit 1; }
for f in "$DEB" "$APPIMAGE"; do
  echo "$(basename "$f"): $(du -h "$f" | cut -f1)  SHA-256 $(sha256sum "$f" | cut -d' ' -f1)"
done
echo "Installers: $OUT/deb, $OUT/appimage"
