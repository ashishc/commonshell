#!/bin/sh
# End-to-end test of the Team panel (apps/desktop/tests/team.side) in a real
# browser, with two throwaway teammates on this machine (relays off):
#   Alice drives the panel (tests/harness/team.html, served by the Vite dev
#   server on 127.0.0.1:1420, its calls going to `cs team api` through
#   tests/harness/team-bridge.mjs); Bob is the `cs` CLI. Then Carol, on a
#   fresh profile, restores the team from Alice's encrypted backup.
# Needs the dev UI running (the app's dev build starts it, or `npx vite` in
# apps/desktop). CS: the cs binary (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
CS="${CS:-$root/target/debug/cs}"
tmp="$(mktemp -d)"
alice="$tmp/alice" bob="$tmp/bob" carol="$tmp/carol" drive="$tmp/drive" src="$tmp/src"
for d in "$alice" "$bob" "$carol"; do
  mkdir -p "$d"
  printf '[sync]\ndevice_name = "%s"\nrelay = false\n' "$(basename "$d")-mac" > "$d/config.toml"
done
mkdir -p "$src"
printf '/// Retries a failed webhook delivery three times with exponential backoff.\nfn retry_webhook() {}\n' > "$src/retry.rs"
printf '# Payments service\n' > "$src/README.md"
export GRAPHITI_MCP_URL=http://127.0.0.1:9/mcp
pids=""
trap 'kill $pids 2>/dev/null; wait 2>/dev/null; rm -rf "$tmp"' EXIT

# Wait until a background `cs team listen` is online (its log says so).
online() { for _ in $(seq 1 60); do grep -q "^Listening" "$1" 2>/dev/null && return 0; sleep 0.5; done; echo "not online: $1" >&2; exit 1; }
# As one teammate: `as alice cs ...`.
as() { who="$1"; shift; COMMONSHELL_HOME="$tmp/$who" CS_MEMORY_HOME="$tmp/$who/memory" "$@"; }
# The same in the background, as its own process (so killing $! stops it): `bg log alice cmd...`.
bg() {
  log="$1" who="$2"; shift 2
  (export COMMONSHELL_HOME="$tmp/$who" CS_MEMORY_HOME="$tmp/$who/memory"; exec "$@") > "$log" 2>&1 &
  pids="$pids $!"
}
bridge() {
  bg "$tmp/bridge-$1.log" "$1" env CS_BIN="$CS" node "$root/apps/desktop/tests/harness/team-bridge.mjs"
  bridge_pid=$!
  for _ in $(seq 1 20); do grep -q "team bridge on" "$tmp/bridge-$1.log" 2>/dev/null && return 0; sleep 0.25; done
  echo "bridge didn't start" >&2; exit 1
}
# Tests hand values (invite link, recovery key) to the shell through this.
python3 -I -c '
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
out = sys.argv[1]
class H(BaseHTTPRequestHandler):
    def do_POST(self):
        open(out, "wb").write(self.rfile.read(int(self.headers.get("content-length", 0))))
        self.send_response(204); self.send_header("access-control-allow-origin", "*"); self.end_headers()
    def log_message(self, *a): pass
HTTPServer(("127.0.0.1", 4892), H).serve_forever()
' "$tmp/handed" &
pids="$pids $!"
for _ in $(seq 1 20); do lsof -iTCP:4892 -sTCP:LISTEN -t >/dev/null 2>&1 && break; sleep 0.25; done

side="$root/apps/desktop/tests/team.side"
run() { "$CS" test --side "$1" --test "$2" --shared-browser --no-visual --no-reflect; }
# The library test adds this folder; the backup test backs up to this one.
sed -e "s#/tmp/cs-ui-src#$src#" -e "s#/tmp/cs-ui-backup#$drive#" "$side" > "$tmp/team.side"
side="$tmp/team.side"

bridge alice
run "$side" "team: start screen asks for a name, a team name or a link"
run "$side" "team: create and invite"
link="$(cat "$tmp/handed")"
run "$side" "team: library add, list and search"

# Bob joins with the link the panel made (Alice online), and shares a learning.
bg "$tmp/alice-listen.log" alice "$CS" team listen --every 3600
listen=$!
online "$tmp/alice-listen.log"
as bob "$CS" team join "$link" --as Bob
# Joining brought the library along: Bob reads a file, fetched from Alice.
as bob "$CS" library read payments retry.rs | grep -q "fn retry_webhook"
kill $listen
# A learning Alice gets when she presses Sync now in the panel.
as bob "$CS" memory record --space team --kind failed --why "the sandbox blocks port 443" \
  --instead "use the local mirror" "npm install inside the build sandbox" > /dev/null
bg "$tmp/bob-listen.log" bob "$CS" team listen --every 3600
online "$tmp/bob-listen.log"
run "$side" "team: teammate joined, roles, sync and remove"
as alice "$CS" memory episodes | grep -q "Bob .*npm install inside the build sandbox"
run "$side" "team: backup on, and the recovery key"
key="$(cat "$tmp/handed")"

# Carol, on a new Mac, restores from Alice's backup folder through the panel.
kill "$bridge_pid"
bridge carol
sed -e "s#__DIR__#$drive#" -e "s#__KEY__#$key#" \
  "$root/apps/desktop/tests/team-restore.template.side" > "$tmp/restore.side"
run "$tmp/restore.side" "team: restore on a new Mac"
as carol "$CS" memory episodes | grep -q "npm install inside the build sandbox"
echo "team UI: all passed"
