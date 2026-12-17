#!/bin/sh
# End-to-end test of Codex tabs with the real Codex (apps/desktop/tests/codex.side;
# cases in apps/desktop/tests/manual/codex.md): a Codex chat tab answers, its command
# approval shows as a permission card that lets it go on, and after switching to
# terminal mode the tab runs Codex's own UI. Needs `codex` logged in (uses a little
# quota), so scripts/test-all.sh runs it only with --with-agents.
# CODEX_MODEL: a model that works for the account (default: Codex's own default).
# PORT: default a free one. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
command -v codex >/dev/null 2>&1 || { echo "SKIP: needs codex on PATH"; exit 77; }
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" work="$(cs_tmp work)" home="$(cs_tmp codex)"
work="$(cd "$work" && pwd -P)"
bridge=""
trap 'kill $bridge 2>/dev/null || true; rm -rf "$state" "$work" "$home"; cs_cleanup' EXIT
engines=""
if [ -n "${CODEX_MODEL:-}" ]; then
  engines=", \"engines\": [{\"id\": \"codex\", \"label\": \"Codex\", \"instructions\": \"AGENTS.md\",
    \"acp\": [\"codex\", \"app-server\", \"-c\", \"model=\\\"$CODEX_MODEL\\\"\"],
    \"pty\": [\"codex\", \"-m\", \"$CODEX_MODEL\"]}]"
fi
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$work", "auto_titles": false$engines}}
JSON
printf '["%s"]\n' "$work" > "$state/trusted-folders.json"
# Codex runs with the person's own HOME (their login); only Commonshell's data is a temp folder.
cs_bridge "$home" "$state" "$port"
cs_side apps/desktop/tests/codex.side "http://127.0.0.1:$port" || { tail -40 "$state/bridge.log"; exit 1; }
[ -f "$work/made-by-codex" ] || { echo "FAIL: the allowed command did not run"; exit 1; }
echo "codex UI: all passed"
