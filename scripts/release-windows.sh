#!/bin/sh
# Release the Commonshell Windows installer, built on a Windows PC over ssh (Rust,
# Node and the Visual Studio C++ build tools installed there; see tests/windows).
#   WINDOWS_HOST=winpc scripts/release-windows.sh            build, sign the update, check
#   WINDOWS_HOST=winpc scripts/release-windows.sh --upload   also upload to dl.commonshell.com
#   scripts/release-windows.sh --installer FILE [--upload]   no PC: sign (and upload) FILE, the
#     installer the "Windows installer" GitHub workflow built from this version
#     (gh run download RUN -n windows-installer)
# The PC builds from a copy of this working tree in %USERPROFILE%\code\commonshell
# (WINDOWS_DIR to change), keeping its build cache. WINDOWS_JOBS: how many
# crates it compiles at once (default 4; fewer if it runs out of memory). The updater key never leaves this
# Mac: the PC builds without it and the installer is signed here. Upload after
# scripts/release-mac.sh --upload for the same version: Windows is added to that
# release's latest.json. The installer is not code-signed, so SmartScreen warns.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
DIR=${WINDOWS_DIR:-code\\commonshell}
BUCKET=${R2_BUCKET:-commonshell-releases}
UPLOAD=no INSTALLER=""
while [ $# -gt 0 ]; do
  case "$1" in
    --upload) UPLOAD=yes ;;
    --installer) INSTALLER=${2:?--installer needs the setup .exe}; shift ;;
    *) echo "usage: scripts/release-windows.sh [--installer FILE] [--upload]" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$INSTALLER" ] || HOST=${WINDOWS_HOST:?set WINDOWS_HOST to the Windows PC (an ssh host), or use --installer FILE}
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  for key in "$HOME/.tauri/commonshell-updater.key" "$HOME/.tauri/pathfinder-updater.key"; do
    if [ -f "$key" ]; then
      TAURI_SIGNING_PRIVATE_KEY=$(cat "$key")
      export TAURI_SIGNING_PRIVATE_KEY
      export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
      break
    fi
  done
fi
[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ] || { echo "No updater key (~/.tauri/commonshell-updater.key)." >&2; exit 1; }

VERSION=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$ROOT/apps/desktop/src-tauri/tauri.conf.json")
SETUP="Commonshell_${VERSION}_x64-setup.exe"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

if [ -n "$INSTALLER" ]; then
  # Built elsewhere: its name must say this version, or the update would be mislabelled.
  [ -f "$INSTALLER" ] || { echo "No such file: $INSTALLER" >&2; exit 1; }
  [ "$(basename "$INSTALLER")" = "$SETUP" ] || { echo "$INSTALLER is not $SETUP (this tree's version)." >&2; exit 1; }
  cp "$INSTALLER" "$WORK/$SETUP"
else
[ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ] || echo "Note: building uncommitted changes."

# 1. This working tree (tracked and new files, not ignored ones) to the PC.
(cd "$ROOT" && git ls-files -co --exclude-standard | while read -r f; do [ -f "$f" ] && echo "$f"; done > "$WORK/files")
tar -cf "$WORK/src.tar" -C "$ROOT" -T "$WORK/files"
ssh "$HOST" "cmd /c if not exist $DIR mkdir $DIR"
scp -q "$WORK/src.tar" "$HOST:$DIR/src.tar"
# (Quoted as one command: otherwise the cd happens in a child shell and tar runs in the home folder.)
ssh "$HOST" "cmd /c \"cd $DIR && tar -xf src.tar && del src.tar\""

# 2. Build the NSIS installer there (no updater artifacts: they would need the key).
printf '%s\r\n' '@echo off' 'set PATH=%USERPROFILE%\.cargo\bin;%PATH%' "set CARGO_BUILD_JOBS=${WINDOWS_JOBS:-4}" "cd /d %USERPROFILE%\\$DIR\\apps\\desktop" \
  'call npm ci || exit /b 1' \
  'call npx tauri build --bundles nsis --config "{\"bundle\":{\"createUpdaterArtifacts\":false}}" || exit /b 1' \
  'echo STEP=done' > "$WORK/build.cmd"
scp -q "$WORK/build.cmd" "$HOST:$DIR/release-build.cmd"
# (A failed build is reported below, with its log.)
ssh "$HOST" "cmd /c $DIR\\release-build.cmd > $DIR\\release-build.log 2>&1" || true
ssh "$HOST" "cmd /c type $DIR\\release-build.log" > "$WORK/build.log" || true
grep -q "STEP=done" "$WORK/build.log" || { tail -40 "$WORK/build.log"; echo "The Windows build failed." >&2; exit 1; }

# 3. Bring the installer back.
# (Forward slashes: scp takes a backslash in the remote path as an escape when downloading.)
scp -q "$HOST:$(printf %s "$DIR" | tr '\\' /)/target/release/bundle/nsis/$SETUP" "$WORK/$SETUP"
fi

# 4. Sign it for the updater, and check its size and hash.
(cd "$ROOT/apps/desktop" && npx tauri signer sign --app-version "$VERSION" "$WORK/$SETUP" >/dev/null)
OUT="$ROOT/target/windows-release"
mkdir -p "$OUT" && cp "$WORK/$SETUP" "$WORK/$SETUP.sig" "$OUT/"
SHA=$(shasum -a 256 "$OUT/$SETUP" | awk '{print $1}')
echo "Installer: $OUT/$SETUP ($(du -m "$OUT/$SETUP" | awk '{print $1}') MB)"
echo "SHA-256:   $SHA"

if [ "$UPLOAD" = yes ]; then
  wrangler() { (cd "$WORK" && "$ROOT/memory/worker/node_modules/.bin/wrangler" "$@"); }
  wrangler r2 object put "$BUCKET/windows/$SETUP" --file "$OUT/$SETUP" \
    --content-type application/vnd.microsoft.portable-executable --remote
  echo "Uploaded: https://dl.commonshell.com/windows/$SETUP"
  # The update: the installer itself (Tauri's Windows updater runs it), then the manifest.
  curl -fsS "https://dl.commonshell.com/updates/latest.json?v=$(date +%s)" -o "$WORK/old.json"
  if node "$ROOT/scripts/update-manifest.mjs" --version "$VERSION" --base-url https://dl.commonshell.com/updates \
    --windows "$OUT/$SETUP" --merge "$WORK/old.json" --out "$WORK/upd"; then
    wrangler r2 object put "$BUCKET/updates/$SETUP" --file "$OUT/$SETUP" \
      --content-type application/vnd.microsoft.portable-executable --remote
    for path in updates/latest.json pathfinder/latest.json; do
      wrangler r2 object put "$BUCKET/$path" --file "$WORK/upd/latest.json" --content-type application/json \
        --cache-control "no-cache, max-age=0" --remote
    done
    echo "Update:   https://dl.commonshell.com/updates/latest.json ($VERSION, with Windows)"
  else
    echo "Not added to the update manifest: release $VERSION for the Mac first." >&2
  fi
fi
