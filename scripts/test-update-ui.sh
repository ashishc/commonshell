#!/bin/sh
# End-to-end test of the title bar's Update button (apps/desktop/tests/update-button.side,
# cases in apps/desktop/tests/manual/update-button.md): with no update there is no button;
# with one offered it shows "Update to <version>" top right with the release notes in its
# tooltip, and clicking it downloads, installs and restarts. The bridge fakes the updater
# from the page's `?update=<version>&notes=...`. Case E (a working session) runs in
# scripts/test-agents-ui.sh, which has a stand-in agent.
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
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$home", "auto_titles": false}}
JSON
cs_bridge "$home/.commonshell" "$state" "$port" HOME="$home"
if [ -n "${SERVE:-}" ]; then echo "serving on http://127.0.0.1:$port"; wait $bridge || cat "$state/bridge.log"; exit 0; fi
for t in "A: no update, no button" "B: offered soon after launch, top right" "C: Settings About still offers it" \
  "D: installing downloads and restarts" "F: the button's text is readable in light and dark"; do
  cs_side apps/desktop/tests/update-button.side "http://127.0.0.1:$port" --test "$t" || { tail -40 "$state/bridge.log"; exit 1; }
done
echo "update button UI: all passed"
