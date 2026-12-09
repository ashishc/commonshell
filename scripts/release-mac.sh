#!/bin/sh
# Release the Commonshell Mac installer: build the universal app, sign it with the
# Developer ID in the login keychain, notarize and staple it, wrap it in a disk image
# (hdiutil, no Finder scripting), then sign, notarize and staple that too.
#   scripts/release-mac.sh            build and check; nothing is uploaded
#   scripts/release-mac.sh --upload   also upload to the R2 bucket behind dl.commonshell.com:
#                                     the disk image, and the signed update installed apps
#                                     download (updates/latest.json; see tauri.conf.json)
#   scripts/release-mac.sh --unsigned build the app and the disk image only: no signing,
#                                     notarization, update archive or upload (the GitHub
#                                     release workflow, which has no certificates; macOS
#                                     warns when opening it)
# NOTES: what changed, shown in the app's update prompt. Never reuse a version number:
# installed apps only update to a higher one.
# Needs a "Developer ID Application" certificate in the keychain and notarytool
# credentials saved as the keychain profile commonshell-notary (NOTARY_PROFILE to change).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PROFILE=${NOTARY_PROFILE:-commonshell-notary}
BUCKET=${R2_BUCKET:-commonshell-releases}
UPLOAD=no UNSIGNED=no
case "${1:-}" in
  "") ;;
  --upload) UPLOAD=yes ;;
  --unsigned) UNSIGNED=yes ;;
  *) echo "usage: scripts/release-mac.sh [--upload | --unsigned]" >&2; exit 2 ;;
esac
export PATH="$HOME/.cargo/bin:$PATH"
# The auto-update package is signed with the updater key (its public half is in tauri.conf.json).
# (The key made before the rename is still called pathfinder-updater.key.)
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  for key in "$HOME/.tauri/commonshell-updater.key" "$HOME/.tauri/pathfinder-updater.key"; do
    if [ -f "$key" ]; then
      # The key itself, not its path: Tauri reads this variable as the key's text.
      TAURI_SIGNING_PRIVATE_KEY=$(cat "$key")
      export TAURI_SIGNING_PRIVATE_KEY
      export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
      break
    fi
  done
fi
if [ "$UPLOAD" = yes ] && [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  echo "No updater key (TAURI_SIGNING_PRIVATE_KEY, or ~/.tauri/commonshell-updater.key): installed apps couldn't verify the update." >&2
  exit 1
fi

if [ "$UNSIGNED" = yes ]; then
  # Unsigned: no updater signature either (an unsigned app must never become an update).
  unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
else
IDENTITY=$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)
[ -n "$IDENTITY" ] || { echo "No Developer ID Application certificate in the keychain." >&2; exit 1; }
# (Checked through a variable: notarytool fails when its output goes to /dev/null.)
_=$(xcrun notarytool history --keychain-profile "$PROFILE" 2>&1) ||
  { echo "No notarytool credentials saved as '$PROFILE'." >&2; exit 1; }
echo "Signing as: $IDENTITY"
fi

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

# 1. Build the app only (the disk image is made below, without Finder). The
# embedding and reranking models go in Resources/models once, instead of inside
# the program, where a universal app would carry them twice (cs-core/src/models.rs).
if [ "$UNSIGNED" = yes ]; then
  (cd "$ROOT/apps/desktop" && npx tauri build --target universal-apple-darwin --bundles app --features external-models \
    --config '{"bundle":{"createUpdaterArtifacts":false}}')
else
  (cd "$ROOT/apps/desktop" && npx tauri build --target universal-apple-darwin --bundles app --features external-models)
fi
MODELS=""
for arch in aarch64 x86_64; do
  out=$(ls -td "$ROOT"/target/$arch-apple-darwin/release/build/cs-core-*/out 2>/dev/null | while read -r d; do
    [ -f "$d/minilm.f16.safetensors" ] && echo "$d" && break; done)
  [ -n "$out" ] || { echo "No models from the $arch build." >&2; exit 1; }
  if [ -z "$MODELS" ]; then MODELS=$out; else
    for f in minilm.f16.safetensors tokenizer.json config.json rerank/model.f16.safetensors rerank/tokenizer.json rerank/config.json; do
      cmp -s "$MODELS/$f" "$out/$f" || { echo "The two builds' $f differ." >&2; exit 1; }
    done
  fi
done
rm -rf "$APP/Contents/Resources/models"
mkdir -p "$APP/Contents/Resources/models/rerank"
for f in minilm.f16.safetensors tokenizer.json config.json rerank/model.f16.safetensors rerank/tokenizer.json rerank/config.json; do
  cp "$MODELS/$f" "$APP/Contents/Resources/models/$f"
done

# Unsigned: the disk image (as in step 4) and stop.
if [ "$UNSIGNED" = yes ]; then
  mkdir -p "$WORK/dmg" "$OUT/dmg"
  cp -R "$APP" "$WORK/dmg/"
  ln -s /Applications "$WORK/dmg/Applications"
  rm -f "$DMG"
  hdiutil create -volname Commonshell -srcfolder "$WORK/dmg" -ov -format UDZO "$DMG"
  echo "Installer (unsigned): $DMG"
  echo "SHA-256:   $(shasum -a 256 "$DMG" | awk '{print $1}')"
  exit 0
fi

# 2. Sign with the hardened runtime and a secure timestamp, as notarization requires:
# the helper programs inside the bundle first (such as Resources/bin/cs), then the app.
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

# 7. The update installed apps download: the notarized, stapled app (not the archive
# tauri build made before signing), signed with the updater key, and the latest.json
# that names it. One universal archive serves both Mac architectures.
UPD="$OUT/updates"
TARBALL="Commonshell_${VERSION}_universal.app.tar.gz"
rm -rf "$UPD" && mkdir -p "$UPD"
if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  (cd "$(dirname "$APP")" && COPYFILE_DISABLE=1 tar -czf "$WORK/$TARBALL" "$(basename "$APP")")
  (cd "$ROOT/apps/desktop" && npx tauri signer sign --app-version "$VERSION" "$WORK/$TARBALL" >/dev/null)
  node "$ROOT/scripts/update-manifest.mjs" --version "$VERSION" --base-url https://dl.commonshell.com/updates \
    --notes "${NOTES:-}" --arm "$WORK/$TARBALL" --intel "$WORK/$TARBALL" --out "$UPD"
else
  echo "No updater key: skipping the update archive (installed apps won't see this release)."
fi

if [ "$UPLOAD" = yes ]; then
  KEY="mac/Commonshell_${VERSION}_universal.dmg"
  (cd "$WORK" && "$ROOT/memory/worker/node_modules/.bin/wrangler" r2 object put "$BUCKET/$KEY" \
    --file "$DMG" --content-type application/x-apple-diskimage --remote)
  echo "Uploaded: https://dl.commonshell.com/$KEY"
  # The archive first, then the manifest that points to it, so no app sees a
  # manifest before its archive exists. The manifest is checked every few hours:
  # it must not be cached for long.
  (cd "$WORK" && "$ROOT/memory/worker/node_modules/.bin/wrangler" r2 object put "$BUCKET/updates/$TARBALL" \
    --file "$UPD/$TARBALL" --content-type application/gzip --remote)
  (cd "$WORK" && "$ROOT/memory/worker/node_modules/.bin/wrangler" r2 object put "$BUCKET/updates/latest.json" \
    --file "$UPD/latest.json" --content-type application/json --cache-control "no-cache, max-age=0" --remote)
  # Apps from 0.1.0 ask updates.commonshell.com/pathfinder/latest.json: the same
  # manifest there reaches them once that host serves this bucket too.
  (cd "$WORK" && "$ROOT/memory/worker/node_modules/.bin/wrangler" r2 object put "$BUCKET/pathfinder/latest.json" \
    --file "$UPD/latest.json" --content-type application/json --cache-control "no-cache, max-age=0" --remote)
  echo "Update:   https://dl.commonshell.com/updates/latest.json ($VERSION)"
fi
