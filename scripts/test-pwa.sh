#!/bin/sh
# End-to-end test of the phone web app: serves the built app on 127.0.0.1, starts a
# stand-in Mac (crates/cs-web/examples/test_mac.rs, relays on: a browser can only
# connect through one, so this needs the internet, and its peer-to-peer endpoint
# listens on all interfaces), and runs tests/commonshell/pwa.side with the Mac's
# pairing code (single use, so each run starts a fresh Mac). scripts/test-all.sh runs
# it only with --with-network. PORT: default a free one. CS_PREBUILT=1 skips the
# app build. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
[ -n "${CS_PREBUILT:-}" ] || (cd apps/desktop && npm run pwa:build >/dev/null)
cargo build -q -p cs-web --example test_mac
port="$(cs_port PORT)"
tmp="$(cs_tmp pwa)"
"${CARGO_TARGET_DIR:-$root/target}/debug/examples/test_mac" "$tmp/mac" > "$tmp/mac.log" 2>&1 &
mac=$!
python3 -I -m http.server "$port" --bind 127.0.0.1 --directory apps/desktop/dist-pwa > "$tmp/web.log" 2>&1 &
web=$!
trap 'kill $mac $web 2>/dev/null || true; wait 2>/dev/null; rm -rf "$tmp"; cs_cleanup' EXIT
cs_wait_log "$tmp/mac.log" "^PAIR" 40
code="$(grep "^PAIR" "$tmp/mac.log" | cut -d' ' -f2)"
[ -n "$code" ] || { echo "the test Mac didn't start" >&2; exit 1; }
sed "s#__CODE__#$code#" tests/commonshell/pwa.side > "$tmp/pwa.side"
cs_side "$tmp/pwa.side" "http://127.0.0.1:$port"
echo "phone web app: all passed"
