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

cs_is_windows() {
  case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) return 0 ;; *) return 1 ;; esac
}

# Native-friendly path: on Git Bash/MSYS2 converts /tmp/... to C:/.../Temp/...
# (forward slashes work in bash, native Windows binaries, JSON and sed).
cs_path() {
  if cs_is_windows; then cygpath -m "$1"; else printf '%s\n' "$1"; fi
}

# Backslash Windows path where a Windows API or env var (USERPROFILE) expects one.
cs_win_path() {
  if cs_is_windows; then cygpath -w "$1"; else printf '%s\n' "$1"; fi
}

cs_exe=""
cs_is_windows && cs_exe=".exe"

root="$(cs_path "${CS_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}")"
cd "$root"
CS="${CS:-$root/target/debug/cs$cs_exe}"
CS_TARGET="${CS_TARGET:-headless}"
CS_TMP="$(cs_path "${CS_TMP:-/tmp}")" # socket paths are short on macOS/Windows: keep homes short

# A new, empty folder: `cs_tmp name`.
cs_tmp() { cs_path "$(mktemp -d "$CS_TMP/cs-${1:-t}.XXXXXX")"; }

# Chrome executable path on this OS, or empty if not found.
cs_chrome() {
  if [ -n "${CS_CHROME:-}" ] && [ -f "$CS_CHROME" ]; then
    cs_path "$CS_CHROME"; return 0
  fi
  if cs_is_windows; then
    for c in \
      "${PROGRAMFILES:-}/Google/Chrome/Application/chrome.exe" \
      "C:/Program Files/Google/Chrome/Application/chrome.exe" \
      "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe" \
      "${LOCALAPPDATA:-}/Google/Chrome/Application/chrome.exe"; do
      [ -n "$c" ] && [ -f "$c" ] && { cs_path "$c"; return 0; }
    done
  elif [ -f "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" ]; then
    printf '%s\n' "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"; return 0
  else
    for c in google-chrome google-chrome-stable chromium chromium-browser; do
      command -v "$c" 2>/dev/null && return 0
    done
  fi
  return 1
}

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
  python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])' | tr -d '\r'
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
  if [ -n "${CHROMEWEBDRIVER:-}" ] && [ -f "$CHROMEWEBDRIVER/chromedriver$cs_exe" ]; then
    PATH="$(cs_path "$CHROMEWEBDRIVER"):$PATH"
    export PATH
    return 0
  fi
  want=""
  if ! cs_is_windows; then
    chrome="$(cs_chrome 2>/dev/null || true)"
    [ -n "$chrome" ] && want="$("$chrome" --version 2>/dev/null | awk '{print $3}')"
  fi
  found=""
  for d in "$COMMONSHELL_HOME" "$HOME/.commonshell" "$HOME/.pathfinder"; do
    [ -d "$d/drivers" ] || continue
    if cs_is_windows; then
      found="$(find "$d/drivers" -type f -name "chromedriver.exe" 2>/dev/null | sort | tail -1)"
    else
      [ -n "$want" ] && found="$(find "$d/drivers" -path "*chromedriver-$want/*" -type f -name chromedriver -perm -u+x 2>/dev/null | head -1)"
      [ -n "$found" ] || found="$(find "$d/drivers" -type f -name chromedriver -perm -u+x 2>/dev/null | sort | tail -1)"
    fi
    [ -n "$found" ] && break
  done
  [ -n "$found" ] || return 0 # cs test downloads one into its home
  if cs_is_windows; then
    PATH="$(cs_path "$(dirname "$found")"):$PATH"
  else
    bin="$COMMONSHELL_HOME/bin"
    mkdir -p "$bin"
    ln -sf "$found" "$bin/chromedriver"
    PATH="$bin:$PATH"
  fi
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
  b_extra=""
  if cs_is_windows; then
    # On Windows, Rust's std::env::home_dir() reads USERPROFILE while some paths read HOME.
    for b_arg in "$@"; do
      case "$b_arg" in
        HOME=*) b_extra="USERPROFILE=$(cs_win_path "${b_arg#HOME=}")" ;;
      esac
    done
  fi
  if [ -n "$b_extra" ]; then
    (exec env COMMONSHELL_HOME="$b_home" CS_MEMORY_HOME="${CS_BRIDGE_MEMORY:-$b_home/memory}" "$b_extra" "$@" \
      "$root/target/debug/examples/bridge$cs_exe" apps/desktop/dist "$b_state" "$b_port") > "$b_state/bridge.log" 2>&1 &
  else
    (exec env COMMONSHELL_HOME="$b_home" CS_MEMORY_HOME="${CS_BRIDGE_MEMORY:-$b_home/memory}" "$@" \
      "$root/target/debug/examples/bridge$cs_exe" apps/desktop/dist "$b_state" "$b_port") > "$b_state/bridge.log" 2>&1 &
  fi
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
        with open(os.path.join(out, name), "wb") as fh:
            fh.write(body or b"1")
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
  if [ -f apps/desktop/node_modules/vite/bin/vite.js ]; then
    (cd apps/desktop && exec node node_modules/vite/bin/vite.js --port "$v_port" --strictPort --host 127.0.0.1) > "$COMMONSHELL_HOME/vite.log" 2>&1 &
  else
    (cd apps/desktop && exec node_modules/.bin/vite --port "$v_port" --strictPort --host 127.0.0.1) > "$COMMONSHELL_HOME/vite.log" 2>&1 &
  fi
  vite=$!
  VITE_URL="http://127.0.0.1:$v_port"
  cs_wait_url "$VITE_URL/tests/harness/phone.html" 60
}

# Remove our own data folder at exit (call from the script's trap).
cs_cleanup() { [ -n "${cs_own_home:-}" ] && rm -rf "$cs_own_home" 2>/dev/null || true; return 0; }
