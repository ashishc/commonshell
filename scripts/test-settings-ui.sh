#!/bin/sh
# End-to-end test of Settings (apps/desktop/tests/settings.side): one section per tab,
# an unsaved change survives switching tabs, and the phone pairing address is saved.
# The real UI on the test bridge, in chat mode, with no agent started.
# PORT: default a free one. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp set)"
bridge=""
trap 'kill $bridge 2>/dev/null || true; wait $bridge 2>/dev/null || true; rm -rf "$state" "$home" 2>/dev/null || true; cs_cleanup' EXIT
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
cs_bridge "$home" "$state" "$port"
cs_side apps/desktop/tests/settings.side "http://127.0.0.1:$port" || { tail -40 "$state/bridge.log"; exit 1; }
echo "settings UI: all passed"
