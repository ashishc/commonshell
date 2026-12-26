#!/bin/sh
# Side-file test for scripts/release-windows.sh --installer: signs a given installer
# without the PC, refuses the wrong one, and uploads only with --upload, the manifest last.
# Nothing leaves this machine: ssh, scp, npx, curl and wrangler are stand-ins.
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; [ ! -f "$T/out" ] || cat "$T/out" >&2; exit 1; }

# A copy of what the script reads, so its output and wrangler are the test's own.
mkdir -p "$T/repo/scripts" "$T/repo/apps/desktop/src-tauri" "$T/repo/memory/worker/node_modules/.bin" "$T/bin"
cp scripts/release-windows.sh scripts/update-manifest.mjs "$T/repo/scripts/"
echo '{"version":"9.8.7"}' > "$T/repo/apps/desktop/src-tauri/tauri.conf.json"
for c in ssh scp; do printf '#!/bin/sh\necho "%s $*" >> "%s/calls"\nexit 1\n' "$c" "$T" > "$T/bin/$c"; done
# `npx tauri signer sign ... FILE` writes FILE.sig.
cat > "$T/bin/npx" <<'EOF'
#!/bin/sh
for f in "$@"; do :; done
echo "signature" > "$f.sig"
EOF
# The live manifest: the Mac release of $LIVE_VERSION.
cat > "$T/bin/curl" <<'EOF'
#!/bin/sh
while [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; shift; done
echo "{\"version\":\"$LIVE_VERSION\",\"notes\":\"n\",\"platforms\":{\"darwin-aarch64\":{\"signature\":\"m\",\"url\":\"u\"}}}" > "$out"
EOF
cat > "$T/bin/wrangler" <<EOF
#!/bin/sh
echo "put \$4" >> "$T/calls"
case "\$4" in */latest.json) while [ \$# -gt 0 ]; do [ "\$1" = --file ] && cp "\$2" "$T/latest.json"; shift; done ;; esac
EOF
cp "$T/bin/wrangler" "$T/repo/memory/worker/node_modules/.bin/wrangler"
chmod +x "$T"/bin/* "$T/repo/memory/worker/node_modules/.bin/wrangler"
run() {
  : > "$T/calls"
  env -u WINDOWS_HOST PATH="$T/bin:$PATH" TAURI_SIGNING_PRIVATE_KEY=test LIVE_VERSION="${LIVE_VERSION:-9.8.7}" \
    sh "$T/repo/scripts/release-windows.sh" "$@" > "$T/out" 2>&1
}
good="$T/Commonshell_9.8.7_x64-setup.exe"
echo installer > "$good"
echo old > "$T/Commonshell_9.8.6_x64-setup.exe"

run && fail "ran with neither a PC nor an installer"
run --bogus && fail "took an unknown option"
run --installer "$T/none.exe" && fail "took a missing file"
run --installer "$T/Commonshell_9.8.6_x64-setup.exe" && fail "took another version's installer"

run --installer "$good" || fail "did not sign the installer"
[ -s "$T/calls" ] && fail "used the PC or uploaded without --upload: $(cat "$T/calls")"
cmp -s "$good" "$T/repo/target/windows-release/$(basename "$good")" || fail "the installer changed"
[ -f "$T/repo/target/windows-release/$(basename "$good").sig" ] || fail "no update signature"

run --installer "$good" --upload || fail "the upload failed"
want="put commonshell-releases/windows/Commonshell_9.8.7_x64-setup.exe
put commonshell-releases/updates/Commonshell_9.8.7_x64-setup.exe
put commonshell-releases/updates/latest.json
put commonshell-releases/pathfinder/latest.json"
[ "$(cat "$T/calls")" = "$want" ] || fail "uploaded: $(cat "$T/calls")"
node -e '
  const p = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).platforms;
  if (!p["darwin-aarch64"] || p["windows-x86_64"].signature !== "signature") process.exit(1);
' "$T/latest.json" || fail "the manifest must keep the Mac and add Windows: $(cat "$T/latest.json")"

# Another version is live for the Mac: the manifest is left alone.
LIVE_VERSION=9.8.6 run --installer "$good" --upload || fail "the upload failed"
grep -q latest.json "$T/calls" && fail "changed another version's manifest"
echo "release-windows.test.sh passed"
