#!/bin/sh
# End-to-end test of the phone web app: builds it, serves it on
# 127.0.0.1:1441, starts a stand-in Mac (crates/cs-web/examples/test_mac.rs,
# relays on: a browser can only connect through one, so this needs the
# internet), and runs tests/commonshell/pwa.side with the Mac's pairing code
# (single use, so each run starts a fresh Mac). CS: the cs binary to run it.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-cs}"
(cd apps/desktop && npm run pwa:build >/dev/null)
cargo build -p cs-web --example test_mac
state="$root/target/test-mac"
rm -rf "$state"
"${CARGO_TARGET_DIR:-$root/target}/debug/examples/test_mac" "$state" > target/test-mac.log 2>&1 &
mac=$!
(cd apps/desktop/dist-pwa && exec python3 -m http.server 1441 --bind 127.0.0.1) > target/pwa-http.log 2>&1 &
web=$!
trap 'kill $mac $web 2>/dev/null' EXIT
for _ in $(seq 1 40); do grep -q "^PAIR" target/test-mac.log 2>/dev/null && break; sleep 1; done
code="$(grep "^PAIR" target/test-mac.log | cut -d' ' -f2)"
[ -n "$code" ] || { echo "the test Mac didn't start" >&2; exit 1; }
sed "s#__CODE__#$code#" tests/commonshell/pwa.side > target/pwa.side
"$CS" test --side target/pwa.side --shared-browser --no-visual --no-reflect
