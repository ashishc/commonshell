#!/bin/sh
# Put Linux installers made by scripts/release-linux.sh (here, on another Linux
# machine, or by the "Linux installers" GitHub workflow) on dl.commonshell.com:
#   scripts/publish-linux.sh DIR...
# DIR holds Commonshell_<version>_<arch>.deb and Commonshell_<version>_<arch>.AppImage
# (and .AppImage.sig when built with the updater key). Each goes to
#   https://dl.commonshell.com/linux/<file name>
# When an AppImage has its .sig and updates/latest.json is for the same version,
# that AppImage is added to latest.json as linux-<arch>, so installed AppImages
# update to it. Run it after scripts/release-mac.sh --upload, which writes latest.json.
# Needs wrangler logged in to the Cloudflare account (memory/worker's wrangler).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUCKET=${R2_BUCKET:-commonshell-releases}
WRANGLER="$ROOT/memory/worker/node_modules/.bin/wrangler"
[ -x "$WRANGLER" ] || WRANGLER="npx wrangler"
[ $# -gt 0 ] || { echo "usage: scripts/publish-linux.sh DIR..." >&2; exit 1; }
VERSION=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$ROOT/apps/desktop/src-tauri/tauri.conf.json")
WORK=$(mktemp -d "${TMPDIR:-/tmp}/cs-publish.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

put() { # put FILE KEY CONTENT-TYPE
  (cd "$WORK" && $WRANGLER r2 object put "$BUCKET/$2" --file "$1" --content-type "$3" --remote >/dev/null)
  echo "Uploaded: https://dl.commonshell.com/$2"
}

found=0 signed=""
for dir in "$@"; do
  for f in "$dir"/Commonshell_"$VERSION"_*.deb "$dir"/Commonshell_"$VERSION"_*.AppImage; do
    [ -f "$f" ] || continue
    found=$((found + 1))
    name=$(basename "$f")
    case "$name" in
      *.deb) put "$f" "linux/$name" application/vnd.debian.binary-package ;;
      *.AppImage)
        put "$f" "linux/$name" application/octet-stream
        [ -f "$f.sig" ] && signed="$signed $f" ;;
    esac
    echo "  SHA-256 $(shasum -a 256 "$f" 2>/dev/null | cut -d' ' -f1 || sha256sum "$f" | cut -d' ' -f1)"
  done
done
[ "$found" -gt 0 ] || { echo "No Commonshell_${VERSION}_* installers in: $*" >&2; exit 1; }

[ -n "$signed" ] || { echo "No signed AppImage: latest.json is unchanged (installed AppImages won't see this release)."; exit 0; }
curl -fsS https://dl.commonshell.com/updates/latest.json -o "$WORK/latest.json"
# shellcheck disable=SC2086
python3 -I - "$WORK/latest.json" "$VERSION" $signed <<'EOF'
import json, os, sys
path, version, files = sys.argv[1], sys.argv[2], sys.argv[3:]
m = json.load(open(path))
if m.get("version") != version:
    sys.exit(f"latest.json is for {m.get('version')}, not {version}: release the Mac app first")
for f in files:
    arch = "x86_64" if "_amd64" in f or "_x86_64" in f else "aarch64"
    m["platforms"][f"linux-{arch}"] = {
        "signature": open(f + ".sig").read().strip(),
        "url": "https://dl.commonshell.com/linux/" + os.path.basename(f),
    }
json.dump(m, open(path, "w"), indent=2)
print("latest.json now lists:", ", ".join(sorted(m["platforms"])))
EOF
put "$WORK/latest.json" updates/latest.json application/json
