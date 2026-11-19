#!/bin/sh
# End-to-end test of the microbrowser floating over the app, picture in picture
# (apps/desktop/tests/microbrowser.side), with the real UI served by the test bridge:
#  1. A browser left by an app that was killed is closed when the app (here the
#     bridge) starts, so tests never run where nobody sees them.
#  2. It floats, moves, resizes, minimizes to a bar, and is remembered; a test
#     running in a browser of its own (microbrowser-ticker.side) shows its pages
#     and its commands tick along the bottom.
#  3. Tabs: a link that opens a new tab shows it; switch, open, close; typing
#     goes into the page (a small site from tests/fixtures/mb-site).
#  4. The commands hide and resize; the page sizes (down to a phone's); the
#     window resizes from its edges.
# CS: the cs binary (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
state="$(mktemp -d)"
# The bridge takes the live socket in its home: a short one of its own (socket
# paths are limited), so it never takes the running app's.
home="$HOME/.cs-mb-test-$$"
mkdir -p "$home"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge="" ticker="" site="" orphan=""
# Close the bridge's browser before stopping it, or its chromedriver outlives it.
stop() {
  [ -n "$bridge" ] && curl -s -m 10 http://127.0.0.1:4871/session -d '{"name":"browse","args":{"action":"close"}}' >/dev/null
  kill $bridge $ticker $site $orphan 2>/dev/null
  sleep 0.5
  rm -rf "$state" "$home"
}
trap stop EXIT

# 1. A chromedriver from this home whose parent is gone, with a browser that
#    browser.json still points to: what a killed app leaves behind.
driver="$(find "$HOME/.commonshell/drivers" -type f -name chromedriver -perm -u+x 2>/dev/null | sort | tail -1)"
[ -n "$driver" ] || { echo "no chromedriver in ~/.commonshell/drivers (run a web test once)" >&2; exit 1; }
mkdir -p "$home/drivers/stale"
cp "$driver" "$home/drivers/stale/chromedriver"
port="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
sh -c "\"$home/drivers/stale/chromedriver\" --port=$port >/dev/null 2>&1 &"
for _ in $(seq 1 40); do curl -sf "http://127.0.0.1:$port/status" >/dev/null && break; sleep 0.25; done
session="$(curl -sf "http://127.0.0.1:$port/session" -H 'Content-Type: application/json' \
  -d '{"capabilities":{"alwaysMatch":{"goog:chromeOptions":{"args":["--headless=new"]}}}}' |
  python3 -c 'import json,sys; print(json.load(sys.stdin)["value"]["sessionId"])')"
printf '{"webdriver": "http://127.0.0.1:%s", "session": "%s"}\n' "$port" "$session" > "$home/browser.json"
orphan="$(pgrep -f "$home/drivers/stale/chromedriver")"
# And a Chrome on the shared browser's profile whose chromedriver was killed outright.
chrome="$(find /Applications/Google\ Chrome.app/Contents/MacOS -name 'Google Chrome' -type f 2>/dev/null | head -1)"
if [ -n "$chrome" ]; then
  sh -c "\"$chrome\" --headless=new --user-data-dir=\"$home/browser-profile\" --remote-debugging-port=0 about:blank >/dev/null 2>&1 &"
  sleep 2
  lone="$(pgrep -f -- "--user-data-dir=$home/browser-profile" | while read -r p; do [ "$(ps -o ppid= -p "$p" | tr -d ' ')" = 1 ] && echo "$p"; done | head -1)"
  [ -n "$lone" ] || { echo "the lone Chrome didn't start" >&2; exit 1; }
fi
[ "$(ps -o ppid= -p "$orphan" | tr -d ' ')" = 1 ] || { echo "the stale driver isn't orphaned" >&2; exit 1; }

(COMMONSHELL_HOME="$home" exec target/debug/examples/bridge apps/desktop/dist "$state" 4871) > "$state/bridge.log" 2>&1 &
bridge=$!
for _ in $(seq 1 60); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
if kill -0 "$orphan" 2>/dev/null; then echo "FAIL: the stale chromedriver is still running" >&2; exit 1; fi
if [ -e "$home/browser.json" ]; then echo "FAIL: browser.json still points to the stale browser" >&2; exit 1; fi
if curl -sf -m 2 "http://127.0.0.1:$port/status" >/dev/null; then echo "FAIL: the stale browser still answers" >&2; exit 1; fi
if [ -n "${lone:-}" ] && kill -0 "$lone" 2>/dev/null; then echo "FAIL: the lone Chrome is still running" >&2; exit 1; fi
orphan=""
echo "stale browser: closed when the bridge started"

(cd apps/desktop/tests/fixtures/mb-site && exec python3 -m http.server 4872 --bind 127.0.0.1) > "$state/site.log" 2>&1 &
site=$!

# 2. Starts once the floating window is open and placed.
(sleep 25; COMMONSHELL_HOME="$home" exec "$CS" test --side apps/desktop/tests/microbrowser-ticker.side --test "ticker: a short run to watch" --no-visual --no-reflect) > "$state/ticker.log" 2>&1 &
ticker=$!
"$CS" test --side apps/desktop/tests/microbrowser.side --test "microbrowser: floats picture in picture with the test's commands" --shared-browser --no-visual --no-reflect
wait $ticker
ticker=""

# 3.
"$CS" test --side apps/desktop/tests/microbrowser.side --test "microbrowser: tabs, links that open tabs, and typing in the page" --shared-browser --no-visual --no-reflect

# 4. Hide and resize the commands; page sizes; resize the window from its edges;
#    a test that fails leaves hidden commands hidden (it starts once they're hidden).
(sleep 45; COMMONSHELL_HOME="$home" exec "$CS" test --side apps/desktop/tests/microbrowser-ticker.side --test "ticker: a run that fails" --no-visual --no-reflect) > "$state/failer.log" 2>&1 &
ticker=$!
"$CS" test --side apps/desktop/tests/microbrowser.side --test "microbrowser: hide and resize the commands, page sizes, resize from edges" --shared-browser --no-visual --no-reflect
wait $ticker || true
ticker=""
echo "microbrowser UI: all passed"
