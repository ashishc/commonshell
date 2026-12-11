#!/bin/sh
# End-to-end test of other coding agents in the app (apps/desktop/tests/agents.side):
# the real UI served by the test bridge, a chat tab running a stand-in ACP agent
# (cs-session's test binary in agent mode, see crates/cs-session/src/acp_tests.rs).
# Then update-button.side's E (a working session asks for a second click), which
# needs that agent. PORT: the bridge's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
# No colour (CI sets CARGO_TERM_COLOR=always), or the line isn't matched.
agent="$(CARGO_TERM_COLOR=never cargo test -p cs-session --lib --no-run 2>&1 | sed -n 's/.*Executable unittests src[/\\]lib\.rs (\(.*\))/\1/p' | tr -d '\r' | tail -1)"
[ -n "$agent" ] && agent="$(cs_path "$agent")"
[ -n "$agent" ] && [ -f "$root/$agent" ] && agent="$root/$agent"
[ -f "$agent" ] && [ -x "$agent" ] || { echo "no cs-session test binary" >&2; exit 1; }
port="$(cs_port PORT)"
state="$(cs_tmp state)" work="$(cs_tmp work)" home="$(cs_tmp home)"
work="$(cs_path "$(cd "$work" && pwd -P)")"
mkdir "$work/.git" # a git project: edits there can be undone (grade G1)
mkdir "$work-untrusted" # a folder never trusted (the refusal test)
if cs_is_windows; then
  fake_acp="$COMMONSHELL_HOME/fake-acp.cmd"
  printf '@echo off\r\nset CS_FAKE_ACP_AGENT=1\r\n"%s" %%*\r\n' "$(cs_win_path "$agent")" > "$fake_acp"
  acp_cmd="\"$fake_acp\""
else
  acp_cmd="\"/usr/bin/env\", \"CS_FAKE_ACP_AGENT=1\", \"$agent\""
fi
bridge=""
trap 'kill $bridge 2>/dev/null || true; wait $bridge 2>/dev/null || true; rm -rf "$state" "$work" "$work-untrusted" "$home" 2>/dev/null || true; cs_cleanup' EXIT
# Shadow (ask for each edit): the first case approves an edit, the second
# switches to Balanced. New settings start on Balanced.
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "permissions": "shadow", "default_cwd": "$work", "engines": [{"id": "fake", "label": "Fake agent",
  "acp": [$acp_cmd, "--exact", "acp_tests::fake_acp_agent", "--nocapture", "--quiet"]}]}}
JSON
# In CI (CS_LOGS set), keep the bridge's state and the screenshots of a failure.
keep_for_ci() {
  [ -n "${CS_LOGS:-}" ] || return 0
  mkdir -p "$CS_LOGS/agents-failure"
  cp -R "$state" "$CS_LOGS/agents-failure/state" 2>/dev/null || :
  cp -R "$COMMONSHELL_HOME/screenshots" "$CS_LOGS/agents-failure/screenshots" 2>/dev/null || :
}
cs_bridge "$home" "$state" "$port"
url="http://127.0.0.1:$port"
if [ -n "${SERVE:-}" ]; then echo "serving on $url"; wait $bridge || cat "$state/bridge.log"; exit 0; fi
for t in "agents: pick another agent, trust the folder, chat, approve its edit" "agents: balanced grading lets a project edit through" \
  "agents: refusing to trust a folder doesn't start the agent" \
  "agents: a closed agent session stays in Sessions history"; do
  cs_side apps/desktop/tests/agents.side "$url" --test "$t" || { tail -40 "$state/bridge.log"; keep_for_ci; exit 1; }
done
test "$(tr -d '\r' < "$work/hello.txt")" = "hi there"

# Update button E: a session waiting for you asks for a second click. A fresh bridge
# (a folder not trusted yet, no tabs), on its own port. Shadow so the stand-in's
# hello.txt edit pauses on a permission card instead of Balanced letting G1 through.
kill $bridge 2>/dev/null; wait $bridge 2>/dev/null || true
rm -rf "$state" "$home" "$work"
mkdir -p "$state" "$work/.git"
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "permissions": "shadow", "default_cwd": "$work", "engines": [{"id": "fake", "label": "Fake agent",
  "acp": [$acp_cmd, "--exact", "acp_tests::fake_acp_agent", "--nocapture", "--quiet"]}]}}
JSON
port="$(cs_port PORT_E)"
cs_bridge "$home" "$state" "$port"
cs_side apps/desktop/tests/update-button-busy.side "http://127.0.0.1:$port" || { tail -40 "$state/bridge.log"; exit 1; }
# Settings: Terminal/Chat applies at once (cases in apps/desktop/tests/manual/instant-mode.md).
cs_side apps/desktop/tests/instant-mode.side "http://127.0.0.1:$port" || { tail -40 "$state/bridge.log"; exit 1; }
echo "agents UI: all passed"
