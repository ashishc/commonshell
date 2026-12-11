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
# The ticker runs start when the main test says it is ready (a request to a
# handoff server), not after a fixed sleep. PORT, SITE_PORT: default free ones.
# See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)" site_port="$(cs_port SITE_PORT)"
state="$(cs_tmp state)"
# The bridge takes the live socket in its home: a short one of its own (socket
# paths are limited), so it never takes the running app's.
home="$(cs_tmp mb)"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge="" ticker="" site="" orphan="" handoff=""
url="http://127.0.0.1:$port"
# Close the bridge's browser before stopping it, or its chromedriver outlives it.
stop() {
  [ -n "$bridge" ] && curl -s -m 10 "$url/session" -d '{"name":"browse","args":{"action":"close"}}' >/dev/null
  kill $bridge $ticker $site $orphan $handoff 2>/dev/null || true
  rm -rf "$state" "$home"
  cs_cleanup
}
trap stop EXIT

# 1. A chromedriver from this home whose parent is gone, with a browser that
#    browser.json still points to: what a killed app leaves behind.
driver="$(command -v chromedriver || true)"
[ -n "$driver" ] || driver="$(find "$HOME/.commonshell/drivers" "$HOME/.pathfinder/drivers" -type f -name chromedriver -perm -u+x 2>/dev/null | sort | tail -1)"
[ -n "$driver" ] || { echo "no chromedriver (run a web test once)" >&2; exit 1; }
mkdir -p "$home/drivers/stale"
cp "$driver" "$home/drivers/stale/chromedriver"
dport="$(cs_port STALE_DRIVER_PORT)"
sh -c "\"$home/drivers/stale/chromedriver\" --port=$dport >/dev/null 2>&1 &"
cs_wait_url "http://127.0.0.1:$dport/status" 10
session="$(curl -sf "http://127.0.0.1:$dport/session" -H 'Content-Type: application/json' \
  -d '{"capabilities":{"alwaysMatch":{"goog:chromeOptions":{"args":["--headless=new"]}}}}' |
  python3 -I -c 'import json,sys; print(json.load(sys.stdin)["value"]["sessionId"])')"
printf '{"webdriver": "http://127.0.0.1:%s", "session": "%s"}\n' "$dport" "$session" > "$home/browser.json"
orphan="$(pgrep -f "$home/drivers/stale/chromedriver")"
# And a Chrome on the shared browser's profile whose chromedriver was killed outright.
chrome="$(find /Applications/Google\ Chrome.app/Contents/MacOS -name 'Google Chrome' -type f 2>/dev/null | head -1)"
lone=""
if [ -n "$chrome" ]; then
  sh -c "\"$chrome\" --headless=new --user-data-dir=\"$home/browser-profile\" --remote-debugging-port=0 about:blank >/dev/null 2>&1 &"
  for _ in $(seq 1 40); do
    lone="$(pgrep -f -- "--user-data-dir=$home/browser-profile" | while read -r p; do [ "$(ps -o ppid= -p "$p" | tr -d ' ')" = 1 ] && echo "$p"; done | head -1)"
    [ -n "$lone" ] && break
    sleep 0.25
  done
  [ -n "$lone" ] || { echo "the lone Chrome didn't start" >&2; exit 1; }
fi
[ "$(ps -o ppid= -p "$orphan" | tr -d ' ')" = 1 ] || { echo "the stale driver isn't orphaned" >&2; exit 1; }

cs_bridge "$home" "$state" "$port"
# Asked to stop, they take a moment to go.
gone() { for _ in $(seq 1 40); do kill -0 "$1" 2>/dev/null || return 0; sleep 0.25; done; return 1; }
gone "$orphan" || true
[ -z "$lone" ] || gone "$lone" || true
if kill -0 "$orphan" 2>/dev/null; then echo "FAIL: the stale chromedriver is still running" >&2; exit 1; fi
if [ -e "$home/browser.json" ]; then echo "FAIL: browser.json still points to the stale browser" >&2; exit 1; fi
if curl -sf -m 2 "http://127.0.0.1:$dport/status" >/dev/null; then echo "FAIL: the stale browser still answers" >&2; exit 1; fi
if [ -n "$lone" ] && kill -0 "$lone" 2>/dev/null; then echo "FAIL: the lone Chrome is still running" >&2; exit 1; fi
orphan=""
echo "stale browser: closed when the bridge started"

(cd apps/desktop/tests/fixtures/mb-site && exec python3 -m http.server "$site_port" --bind 127.0.0.1) > "$state/site.log" 2>&1 &
site=$!
cs_wait_url "http://127.0.0.1:$site_port/index.html" 10
cs_handoff "$state/handed"
sed -e "s#127.0.0.1:4872#127.0.0.1:$site_port#g" -e "s#__HANDOFF__#$handoff_port#g" \
  apps/desktop/tests/microbrowser.side > "$state/microbrowser.side"
side="$state/microbrowser.side"
# A run in a browser of its own, streaming to the bridge (as `cs test` streams to the app),
# once the main test hands over $1.
ticker_after() {
  (cs_wait_file "$state/handed/$1" 120 &&
    COMMONSHELL_HOME="$home" exec "$CS" test "$url" --side apps/desktop/tests/microbrowser-ticker.side --test "$2" --no-visual --no-reflect) > "$state/$1.log" 2>&1 &
  ticker=$!
}

# 2. The ticker starts once the floating window is open and placed.
ticker_after ticker "ticker: a short run to watch"
cs_side "$side" "$url" --test "microbrowser: floats picture in picture with the test's commands" || { tail -40 "$state/bridge.log"; exit 1; }
wait $ticker
ticker=""

# 3.
cs_side "$side" "$url" --test "microbrowser: tabs, links that open tabs, and typing in the page" || { tail -40 "$state/bridge.log"; exit 1; }

# 4. Hide and resize the commands; page sizes; resize the window from its edges;
#    a test that fails leaves hidden commands hidden (it starts once they're hidden).
ticker_after failer "ticker: a run that fails"
cs_side "$side" "$url" --test "microbrowser: hide and resize the commands, page sizes, resize from edges" || { tail -40 "$state/bridge.log"; exit 1; }
wait $ticker || true
ticker=""
echo "microbrowser UI: all passed"
