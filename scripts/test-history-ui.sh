#!/bin/sh
# End-to-end test of Kiro conversations in the session history
# (apps/desktop/tests/session-history.side): a closed Kiro tab is listed with
# Kiro's first prompt and time, read from a stand-in ~/.kiro/sessions.
# SERVE=1: only set up and serve on PORT (default: a free one), for manual checks.
# See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp home)"
bridge=""
trap 'kill $bridge 2>/dev/null || true; wait $bridge 2>/dev/null || true; rm -rf "$state" "$home" 2>/dev/null || true; cs_cleanup' EXIT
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
cs_bridge "$home/.commonshell" "$state" "$port" HOME="$home"
if [ -n "${SERVE:-}" ]; then echo "serving on http://127.0.0.1:$port"; wait $bridge || cat "$state/bridge.log"; exit 0; fi
cs_side apps/desktop/tests/session-history.side "http://127.0.0.1:$port" || { tail -40 "$state/bridge.log"; exit 1; }
echo "session history UI: all passed"
