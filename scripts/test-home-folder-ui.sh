#!/bin/sh
# End-to-end test of the home-folder card (apps/desktop/tests/home-folder.side; cases in
# apps/desktop/tests/manual/home-folder.md): a tab whose folder is home starts no agent
# until the person picks. The real UI on the test bridge, terminal mode, a stand-in
# `claude`, and HOME pointed at a temp folder (with a `shop` project in it), so new tabs
# open in that home. PORT: default a free one. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
tmp="$(cs_tmp hf)"
tmp="$(cd "$tmp" && pwd -P)"
bridge=""
trap 'kill $bridge 2>/dev/null || true; rm -rf "$tmp"; cs_cleanup' EXIT
mkdir -p "$tmp/home/.commonshell" "$tmp/home/shop" "$tmp/state"
printf '#!/bin/sh\nread -r line\n' > "$tmp/claude"
chmod +x "$tmp/claude"
cat > "$tmp/state/sessions.json" <<JSON
{"settings": {"mode": "terminal", "claude_path": "$tmp/claude", "auto_titles": false}}
JSON
cs_bridge "$tmp/home/.commonshell" "$tmp/state" "$port" HOME="$tmp/home"
cs_side apps/desktop/tests/home-folder.side "http://127.0.0.1:$port" || { tail -40 "$tmp/state/bridge.log"; exit 1; }
echo "home folder UI: all passed"
