#!/bin/sh
# End-to-end test of switching Settings → Mode from Terminal to Chat with the real
# agents (apps/desktop/tests/mode-switch.side; cases in apps/desktop/tests/manual/chat-mode.md):
# a Claude Code tab and a Kiro tab start in terminal mode in a trusted folder, the mode
# switches to chat, and both keep going and answer. Needs `claude` and `kiro-cli` logged
# in (uses a little quota), so scripts/test-all.sh runs it only with --with-agents.
# PORT: default a free one. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
command -v claude >/dev/null 2>&1 && command -v kiro-cli >/dev/null 2>&1 ||
  { echo "SKIP: needs claude and kiro-cli on PATH"; exit 77; }
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" work="$(cs_tmp work)" home="$(cs_tmp ms)"
work="$(cd "$work" && pwd -P)"
bridge=""
trap 'kill $bridge 2>/dev/null || true; rm -rf "$state" "$work" "$home"; cs_cleanup' EXIT
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "terminal", "default_cwd": "$work", "auto_titles": false}}
JSON
printf '["%s"]\n' "$work" > "$state/trusted-folders.json"
# The agents run with the person's own HOME (their logins); only Commonshell's data is a temp folder.
cs_bridge "$home" "$state" "$port"
cs_side apps/desktop/tests/mode-switch.side "http://127.0.0.1:$port" || { tail -40 "$state/bridge.log"; exit 1; }
echo "mode switch UI: all passed"
