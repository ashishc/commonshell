#!/bin/sh
# End-to-end test of the Browser button's in-use light (apps/desktop/tests/browser-led.side),
# with the real UI served by the test bridge on port 4878. Its HOME is a short folder of its
# own, so it takes its own live socket and shared browser, never the running app's. Run
# events go to that socket the way `cs test` sends them.
# CS: the cs binary that runs the .side (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
state="$(mktemp -d)" home="$HOME/.cs-led-$$"
mkdir -p "$home/.commonshell/drivers" "$home/.claude"
cp -R "$HOME/.commonshell/drivers/." "$home/.commonshell/drivers/" 2>/dev/null || true
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
api() { curl -s -m 90 http://127.0.0.1:4878/session -d "$1" >/dev/null; }
stop() { api '{"name":"browse","args":{"action":"close"}}' || true; kill $bridge 2>/dev/null; rm -rf "$state" "$home"; }
(HOME="$home" exec target/debug/examples/bridge apps/desktop/dist "$state" 4878) > "$state/bridge.log" 2>&1 &
bridge=$!
trap stop EXIT
for _ in $(seq 1 40); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
live() {
  python3 -I -c 'import socket,sys; s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())' \
    "$home/.commonshell/live.sock" "$1"
}
run() { "$CS" test --side apps/desktop/tests/browser-led.side --test "$1" --shared-browser --no-visual --no-reflect; }
run "no light while nothing uses the microbrowser"
live '{"type":"run_start","run_id":"led1","name":"led","base_url":"http://example.test","steps":[{"index":0,"command":"pause","target":"9000","value":""}]}'
sleep 1 # the bridge reads the event, then the page gets it
run "the light pulses while a test runs"
live '{"type":"run_end","run_id":"led1","passed":true,"final_url":"http://example.test"}'
sleep 1
run "the light goes off when the run ends"
api '{"name":"browse","args":{"action":"open","url":"about:blank"}}'
run "the light stays on while the shared browser is open"
api '{"name":"browse","args":{"action":"close"}}'
run "the light goes off once the shared browser closes"
echo "browser LED UI: all passed"
