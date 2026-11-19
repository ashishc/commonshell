#!/bin/sh
# End-to-end test of the title bar's Update button (apps/desktop/tests/update-button.side):
# with no update there is no button; with one offered it shows "Update to <version>" top
# right with the release notes in its tooltip, and clicking it downloads, installs and
# restarts. The bridge fakes the updater from the page's `?update=<version>&notes=...`.
# SERVE=1: only set up and serve on PORT (default 4880), for manual checks.
# CS: the cs binary to run the test (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
PORT="${PORT:-4880}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
state="$(mktemp -d /tmp/pfu-state.XXXX)" home="$(mktemp -d /tmp/pfu-home.XXXX)"
trap 'kill $bridge 2>/dev/null; rm -rf "$state" "$home"' EXIT
mkdir -p "$home/.commonshell" "$home/.claude" # the bridge expects these
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$home", "auto_titles": false}}
JSON
(HOME="$home" exec target/debug/examples/bridge apps/desktop/dist "$state" "$PORT") > "$state/bridge.log" 2>&1 &
bridge=$!
for _ in $(seq 1 40); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
if [ -n "${SERVE:-}" ]; then echo "serving on http://127.0.0.1:$PORT"; wait $bridge || cat "$state/bridge.log"; exit 0; fi
"$CS" test --side apps/desktop/tests/update-button.side --shared-browser --no-visual --no-reflect || { tail -40 "$state/bridge.log"; exit 1; }
echo "update button UI: all passed"
