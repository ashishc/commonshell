#!/bin/sh
# End-to-end test of Kiro conversations in the session history
# (apps/desktop/tests/session-history.side): a closed Kiro tab is listed with
# Kiro's first prompt and time, read from a stand-in ~/.kiro/sessions.
# SERVE=1: only set up and serve on PORT (default 4875), for manual checks.
# CS: the cs binary to run the test (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
PORT="${PORT:-4875}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
state="$(mktemp -d)" home="$(mktemp -d)"
trap 'kill $bridge 2>/dev/null; rm -rf "$state" "$home"' EXIT
mkdir -p "$home/.commonshell" "$home/.claude" # the bridge expects these
kiro="$home/.kiro/sessions/ecbac375510ee918/sess_hist"
mkdir -p "$kiro"
cat > "$kiro/session.json" <<JSON
{"id": "sess_hist", "title": "Fix Dropdown", "lastModifiedAt": "2026-11-10T15:00:00.000Z"}
JSON
cat > "$kiro/messages.jsonl" <<JSON
{"payload": {"type": "agent_note", "content": "<session_context>"}}
{"payload": {"type": "user", "content": "Fix the dropdown, it is cut in half"}}
JSON
now=$(date +%s)
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$home", "auto_titles": false},
 "recent": [
  {"id": "tab-kiro", "title": "Kiro dropdown fix", "cwd": "$home", "closed_at": $now, "engine": "kiro", "engine_session": "sess_hist"},
  {"id": "tab-kiro-none", "title": "Kiro never started", "cwd": "$home", "closed_at": $now, "engine": "kiro"}
 ]}
JSON
(HOME="$home" exec target/debug/examples/bridge apps/desktop/dist "$state" "$PORT") > "$state/bridge.log" 2>&1 &
bridge=$!
for _ in $(seq 1 40); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
if [ -n "${SERVE:-}" ]; then echo "serving on http://127.0.0.1:$PORT"; wait $bridge || cat "$state/bridge.log"; exit 0; fi
"$CS" test --side apps/desktop/tests/session-history.side --shared-browser --no-visual --no-reflect || { tail -40 "$state/bridge.log"; exit 1; }
echo "session history UI: all passed"
