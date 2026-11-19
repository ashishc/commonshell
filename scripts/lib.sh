# Shared by scripts/test-*.sh: `. "$(dirname "$0")/lib.sh"` after `set -eu`.
#
# - Never touches the person's own Commonshell: `cs test` gets a data folder of
#   its own (COMMONSHELL_HOME, a temp folder unless the caller set one), and so
#   does every bridge (cs_home). The running app's live socket, shared browser
#   and screenshots stay out of it.
# - Ports: cs_port NAME DEFAULT gives $NAME from the environment, else a free one.
# - Builds: CS_PREBUILT=1 (set by scripts/test-all.sh) skips them; it has built once.
# - Where tests run: CS_TARGET (default headless). microbrowser runs in the
#   bridge's own browser, which is also headless, never the app's.

root="${CS_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
CS_TARGET="${CS_TARGET:-headless}"
CS_TMP="${CS_TMP:-/tmp}" # socket paths are short on macOS: keep homes short

# A new, empty folder: `cs_tmp name`.
cs_tmp() { mktemp -d "$CS_TMP/cs-${1:-t}.XXXXXX"; }

# The data folder for `cs test` and the CLI.
if [ -z "${COMMONSHELL_HOME:-}" ]; then
  COMMONSHELL_HOME="$(cs_tmp run)"
  cs_own_home="$COMMONSHELL_HOME"
  trap 'cs_cleanup' EXIT # a script's own trap replaces this one and calls cs_cleanup
fi
export COMMONSHELL_HOME
export CS_MEMORY_HOME="${CS_MEMORY_HOME:-$COMMONSHELL_HOME/memory}"
export GRAPHITI_MCP_URL="${GRAPHITI_MCP_URL:-http://127.0.0.1:9/mcp}"

# A free port on 127.0.0.1, or $1 from the environment: `port=$(cs_port PORT)`.
cs_port() {
  eval "v=\${$1:-}"
  if [ -n "$v" ]; then echo "$v"; return; fi
  python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

# Wait until a file contains a line matching a pattern: `cs_wait_log file pattern [seconds]`.
cs_wait_log() {
  n=$(( ${3:-15} * 4 ))
  while [ "$n" -gt 0 ]; do
    grep -q "$2" "$1" 2>/dev/null && return 0
    sleep 0.25; n=$((n - 1))
  done
  echo "timed out waiting for '$2' in $1" >&2; tail -20 "$1" >&2 2>/dev/null; return 1
}

# Wait until an URL answers: `cs_wait_url url [seconds]`.
cs_wait_url() {
  n=$(( ${2:-15} * 4 ))
  while [ "$n" -gt 0 ]; do
    curl -sf -o /dev/null -m 2 "$1" && return 0
    sleep 0.25; n=$((n - 1))
  done
  echo "timed out waiting for $1" >&2; return 1
}

# Wait until a file exists and isn't empty: `cs_wait_file file [seconds]`.
cs_wait_file() {
  n=$(( ${2:-15} * 4 ))
  while [ "$n" -gt 0 ]; do
    [ -s "$1" ] && return 0
    sleep 0.25; n=$((n - 1))
  done
  echo "timed out waiting for $1" >&2; return 1
}

# chromedriver on PATH, so a fresh data folder doesn't download one: the newest
# one already fetched for this Chrome (by the app or an earlier run).
cs_chromedriver() {
  command -v chromedriver >/dev/null 2>&1 && return 0
  chrome="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
  want="$("$chrome" --version 2>/dev/null | awk '{print $3}')"
  found=""
  for d in "$COMMONSHELL_HOME" "$HOME/.commonshell" "$HOME/.pathfinder"; do
    [ -d "$d/drivers" ] || continue
    [ -n "$want" ] && found="$(find "$d/drivers" -path "*chromedriver-$want/*" -type f -name chromedriver -perm -u+x 2>/dev/null | head -1)"
    [ -n "$found" ] || found="$(find "$d/drivers" -type f -name chromedriver -perm -u+x 2>/dev/null | sort | tail -1)"
    [ -n "$found" ] && break
  done
  [ -n "$found" ] || return 0 # cs test downloads one into its home
  bin="$COMMONSHELL_HOME/bin"
  mkdir -p "$bin"
  ln -sf "$found" "$bin/chromedriver"
  PATH="$bin:$PATH"
  export PATH
}
cs_chromedriver

# Build what the UI tests need, unless scripts/test-all.sh already did.
cs_build_ui() {
  [ -n "${CS_PREBUILT:-}" ] && return 0
  (cd apps/desktop && npx vite build >/dev/null)
  cargo build -q -p cs-cli -p cs-session --bin cs --example bridge
}

# Start the test bridge: `cs_bridge home state port [env...]`; sets $bridge, logs to $state/bridge.log.
# The bridge gets the data folder `home` (its live socket and browser), never ours.
cs_bridge() {
  b_home="$1" b_state="$2" b_port="$3"; shift 3
  mkdir -p "$b_home"
  (env COMMONSHELL_HOME="$b_home" CS_MEMORY_HOME="${CS_BRIDGE_MEMORY:-$b_home/memory}" "$@" \
    "$root/target/debug/examples/bridge" apps/desktop/dist "$b_state" "$b_port") > "$b_state/bridge.log" 2>&1 &
  bridge=$!
  cs_wait_log "$b_state/bridge.log" "bridge on" 20
}

# Run a .side file: `cs_side file [base-url] [cs test flags...]`, on $CS_TARGET.
cs_side() {
  f="$1"; shift
  url=""
  case "${1:-}" in http://*|https://*) url="$1"; shift ;; esac
  # shellcheck disable=SC2086
  "$CS" test $url --side "$f" --target "$CS_TARGET" --no-visual --no-reflect "$@"
}

# Tests hand values or "I got here" to the shell: `cs_handoff dir` serves 127.0.0.1:$handoff_port
# (pid $handoff), and a request to /<name> (body optional) writes dir/<name>. In a .side file:
# executeScript fetch('http://127.0.0.1:<port>/<name>', {method: 'POST', mode: 'no-cors', body: ...}).
cs_handoff() {
  mkdir -p "$1"
  handoff_port="$(cs_port HANDOFF_PORT)"
  python3 -I -c '
import os, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
out = sys.argv[1]
class H(BaseHTTPRequestHandler):
    def save(self):
        name = os.path.basename(self.path.split("?")[0]) or "handed"
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        open(os.path.join(out, name), "wb").write(body or b"1")
        self.send_response(204); self.send_header("access-control-allow-origin", "*"); self.end_headers()
    do_POST = do_GET = save
    def log_message(self, *a): pass
HTTPServer(("127.0.0.1", int(sys.argv[2])), H).serve_forever()
' "$1" "$handoff_port" &
  handoff=$!
  cs_wait_url "http://127.0.0.1:$handoff_port/.ready" 10
  rm -f "$1/.ready"
}

# The Vite dev server for tests/harness/*.html: $VITE_URL if set (scripts/test-all.sh
# starts one for every suite), else one of our own on a free port (pid $vite).
vite=""
cs_vite() {
  if [ -n "${VITE_URL:-}" ]; then return 0; fi
  v_port="$(cs_port VITE_PORT)"
  (cd apps/desktop && exec node_modules/.bin/vite --port "$v_port" --strictPort --host 127.0.0.1) > "$COMMONSHELL_HOME/vite.log" 2>&1 &
  vite=$!
  VITE_URL="http://127.0.0.1:$v_port"
  cs_wait_url "$VITE_URL/tests/harness/phone.html" 60
}

# Remove our own data folder at exit (call from the script's trap).
cs_cleanup() { [ -n "${cs_own_home:-}" ] && rm -rf "$cs_own_home"; return 0; }
