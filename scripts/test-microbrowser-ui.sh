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
bridge="" ticker="" site="" orphan="" lone="" handoff=""
url="http://127.0.0.1:$port"
pid_alive() {
  if cs_is_windows; then
    python3 -I - "$1" <<'PY'
import ctypes, sys
pid = int(sys.argv[1])
h = ctypes.windll.kernel32.OpenProcess(0x1000, False, pid)
if not h:
    sys.exit(1)
code = ctypes.c_ulong()
ok = ctypes.windll.kernel32.GetExitCodeProcess(h, ctypes.byref(code))
ctypes.windll.kernel32.CloseHandle(h)
sys.exit(0 if ok and code.value == 259 else 1)
PY
  else
    kill -0 "$1" 2>/dev/null
  fi
}
kill_orphan() {
  for p in "$@"; do
    [ -n "$p" ] || continue
    if cs_is_windows; then
      taskkill //F //T //PID "$p" >/dev/null 2>&1 || true
    else
      kill "$p" 2>/dev/null || true
    fi
  done
}
# Close the bridge's browser before stopping it, or its chromedriver outlives it.
stop() {
  [ -n "$bridge" ] && curl -s -m 10 "$url/session" -d '{"name":"browse","args":{"action":"close"}}' >/dev/null || true
  kill $bridge $ticker $site $handoff 2>/dev/null || true
  kill_orphan "$orphan" "$lone"
  wait $bridge $ticker $site $handoff 2>/dev/null || true
  rm -rf "$state" "$home" 2>/dev/null || true
  cs_cleanup
}
trap stop EXIT

# 1. A chromedriver from this home whose parent is gone, with a browser that
#    browser.json still points to: what a killed app leaves behind.
driver="$(command -v chromedriver || true)"
if [ -z "$driver" ]; then
  if cs_is_windows; then
    driver="$(find "$HOME/.commonshell/drivers" "$HOME/.pathfinder/drivers" -type f -name chromedriver.exe 2>/dev/null | sort | tail -1)"
  else
    driver="$(find "$HOME/.commonshell/drivers" "$HOME/.pathfinder/drivers" -type f -name chromedriver -perm -u+x 2>/dev/null | sort | tail -1)"
  fi
fi
[ -n "$driver" ] || { echo "no chromedriver (run a web test once)" >&2; exit 1; }
mkdir -p "$home/drivers/stale"
stale_driver="$home/drivers/stale/chromedriver$cs_exe"
cp "$driver" "$stale_driver"
dport="$(cs_port STALE_DRIVER_PORT)"
chrome="$(cs_chrome 2>/dev/null || true)"
if cs_is_windows; then
  # Spawn from a short-lived Python parent that exits immediately so the child's
  # parent PID is gone (Windows orphan semantics, matched by driver::stop_orphans).
  spawn_win_orphan() {
    python3 -I - "$@" <<'PY' | tr -d '\r'
import subprocess, sys
flags = subprocess.CREATE_NEW_PROCESS_GROUP | subprocess.DETACHED_PROCESS | subprocess.CREATE_NO_WINDOW
p = subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=flags)
print(p.pid)
PY
  }
  orphan="$(spawn_win_orphan "$(cs_win_path "$stale_driver")" "--port=$dport")"
  cs_wait_url "http://127.0.0.1:$dport/status" 10
  session="$(curl -sf "http://127.0.0.1:$dport/session" -H 'Content-Type: application/json' \
    -d '{"capabilities":{"alwaysMatch":{"goog:chromeOptions":{"args":["--headless=new"]}}}}' |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["value"]["sessionId"])' | tr -d '\r')"
  printf '{"webdriver": "http://127.0.0.1:%s", "session": "%s"}\n' "$dport" "$session" > "$home/browser.json"
  if [ -n "$chrome" ]; then
    lone="$(spawn_win_orphan "$(cs_win_path "$chrome")" --headless=new "--user-data-dir=$(cs_win_path "$home/browser-profile")" --remote-debugging-port=0 about:blank)"
    pid_alive "$lone" || { echo "the lone Chrome didn't start" >&2; exit 1; }
  fi
  pid_alive "$orphan" || { echo "the stale driver isn't running" >&2; exit 1; }
else
  sh -c "\"$stale_driver\" --port=$dport >/dev/null 2>&1 &"
  cs_wait_url "http://127.0.0.1:$dport/status" 10
  session="$(curl -sf "http://127.0.0.1:$dport/session" -H 'Content-Type: application/json' \
    -d '{"capabilities":{"alwaysMatch":{"goog:chromeOptions":{"args":["--headless=new"]}}}}' |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["value"]["sessionId"])')"
  printf '{"webdriver": "http://127.0.0.1:%s", "session": "%s"}\n' "$dport" "$session" > "$home/browser.json"
  orphan="$(pgrep -f "$stale_driver")"
  # And a Chrome on the shared browser's profile whose chromedriver was killed outright.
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
fi

cs_bridge "$home" "$state" "$port"
# Asked to stop, they take a moment to go.
gone() { for _ in $(seq 1 40); do pid_alive "$1" || return 0; sleep 0.25; done; return 1; }
gone "$orphan" || true
[ -z "$lone" ] || gone "$lone" || true
if pid_alive "$orphan"; then echo "FAIL: the stale chromedriver is still running" >&2; exit 1; fi
if [ -e "$home/browser.json" ]; then echo "FAIL: browser.json still points to the stale browser" >&2; exit 1; fi
if curl -sf -m 2 "http://127.0.0.1:$dport/status" >/dev/null; then echo "FAIL: the stale browser still answers" >&2; exit 1; fi
if [ -n "$lone" ] && pid_alive "$lone"; then echo "FAIL: the lone Chrome is still running" >&2; exit 1; fi
orphan="" lone=""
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

# In CI (CS_LOGS set), keep the bridge's log and screenshots on failure.
keep_for_ci() {
  [ -n "${CS_LOGS:-}" ] || return 0
  mkdir -p "$CS_LOGS/microbrowser-failure"
  cp "$state/bridge.log" "$CS_LOGS/microbrowser-failure/bridge.log" 2>/dev/null || :
  cp -R "$COMMONSHELL_HOME/screenshots" "$CS_LOGS/microbrowser-failure/screenshots" 2>/dev/null || :
}

# 2. The ticker starts once the floating window is open and placed.
ticker_after ticker "ticker: a short run to watch"
cs_side "$side" "$url" --test "microbrowser: floats picture in picture with the test's commands" || { tail -40 "$state/bridge.log"; keep_for_ci; exit 1; }
wait $ticker
ticker=""

# 3.
cs_side "$side" "$url" --test "microbrowser: tabs, links that open tabs, and typing in the page" || { tail -40 "$state/bridge.log"; keep_for_ci; exit 1; }

# 4. Hide and resize the commands; page sizes; resize the window from its edges;
#    a test that fails leaves hidden commands hidden (it starts once they're hidden).
ticker_after failer "ticker: a run that fails"
cs_side "$side" "$url" --test "microbrowser: hide and resize the commands, page sizes, resize from edges" || { tail -40 "$state/bridge.log"; keep_for_ci; exit 1; }
wait $ticker || true
ticker=""
echo "microbrowser UI: all passed"
