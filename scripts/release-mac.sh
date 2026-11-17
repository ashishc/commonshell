#!/bin/sh
# Release the Commonshell Mac installer: build the universal app, sign it with the
# Developer ID in the login keychain, notarize and staple it, wrap it in a disk image
# (hdiutil, no Finder scripting), then sign, notarize and staple that too.
#   scripts/release-mac.sh            build and check; nothing is uploaded
#   scripts/release-mac.sh --upload   also upload to the R2 bucket behind dl.commonshell.com
# Needs a "Developer ID Application" certificate in the keychain and notarytool
# credentials saved as the keychain profile commonshell-notary (NOTARY_PROFILE to change).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PROFILE=${NOTARY_PROFILE:-commonshell-notary}
BUCKET=${R2_BUCKET:-commonshell-releases}
UPLOAD=no
[ "${1:-}" = "--upload" ] && UPLOAD=yes
export PATH="$HOME/.cargo/bin:$PATH"
# The auto-update package is signed with the updater key (its public half is in tauri.conf.json).
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ] && [ -f "$HOME/.tauri/pathfinder-updater.key" ]; then
  export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/pathfinder-updater.key"
  export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
fi

IDENTITY=$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)
[ -n "$IDENTITY" ] || { echo "No Developer ID Application certificate in the keychain." >&2; exit 1; }
# (Checked through a variable: notarytool fails when its output goes to /dev/null.)
_=$(xcrun notarytool history --keychain-profile "$PROFILE" 2>&1) ||
  { echo "No notarytool credentials saved as '$PROFILE'." >&2; exit 1; }
echo "Signing as: $IDENTITY"

VERSION=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$ROOT/apps/desktop/src-tauri/tauri.conf.json")
OUT="$ROOT/target/universal-apple-darwin/release/bundle"
APP="$OUT/macos/Commonshell.app"
DMG="$OUT/dmg/Commonshell_${VERSION}_universal.dmg"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# Send a file to Apple and wait; stop with Apple's log unless it is accepted.
notarize() {
  out=$(xcrun notarytool submit "$1" --keychain-profile "$PROFILE" --wait 2>&1) || true
  echo "$out"
  if ! echo "$out" | grep -q "status: Accepted"; then
    id=$(echo "$out" | sed -n 's/^ *id: //p' | head -n 1)
    [ -n "$id" ] && xcrun notarytool log "$id" --keychain-profile "$PROFILE"
    echo "Notarization of $1 was not accepted." >&2
    exit 1
  fi
}

# 1. Build the app only (the disk image is made below, without Finder).
(cd "$ROOT/apps/desktop" && npx tauri build --target universal-apple-darwin --bundles app)

# 2. Sign with the hardened runtime and a secure timestamp, as notarization requires:
# the helper programs inside the bundle first (such as Resources/bin/pf), then the app.
MAIN=$(/usr/libexec/PlistBuddy -c "Print :CFBundleExecutable" "$APP/Contents/Info.plist")
find "$APP/Contents" -type f -perm -u+x ! -path "*/MacOS/$MAIN" | while read -r f; do
  if file -b "$f" | grep -q "Mach-O"; then
    codesign --force --options runtime --timestamp --sign "$IDENTITY" "$f"
  fi
done
codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
codesign --verify --strict --verbose=2 "$APP"

# 3. Notarize the app and staple the ticket to it, so it also opens offline.
ditto -c -k --keepParent "$APP" "$WORK/Commonshell.zip"
notarize "$WORK/Commonshell.zip"
xcrun stapler staple "$APP"

# 4. The disk image: the app and a link to Applications.
mkdir -p "$WORK/dmg" "$OUT/dmg"
cp -R "$APP" "$WORK/dmg/"
ln -s /Applications "$WORK/dmg/Applications"
rm -f "$DMG"
hdiutil create -volname Commonshell -srcfolder "$WORK/dmg" -ov -format UDZO "$DMG"

# 5. Sign, notarize and staple the disk image.
codesign --force --timestamp --sign "$IDENTITY" "$DMG"
notarize "$DMG"
xcrun stapler staple "$DMG"

# 6. What Gatekeeper will say to someone who downloads it.
spctl --assess --type execute --verbose=2 "$APP"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"
SHA=$(shasum -a 256 "$DMG" | awk '{print $1}')
echo "Installer: $DMG"
echo "SHA-256:   $SHA"

if [ "$UPLOAD" = yes ]; then
  KEY="mac/Commonshell_${VERSION}_universal.dmg"
  (cd "$WORK" && "$ROOT/memory/worker/node_modules/.bin/wrangler" r2 object put "$BUCKET/$KEY" \
    --file "$DMG" --content-type application/x-apple-diskimage --remote)
  echo "Uploaded: https://dl.commonshell.com/$KEY"
fi
