#!/bin/sh
# End-to-end test of the Mac app's usage counts (apps/desktop/tests/telemetry.side),
# with the real UI served by the test bridge, in a data folder of its own:
#  1. Counting is on by default: Settings counts, and About lists what is counted.
#  2. Switching it off stops counting (and clears what was waiting); switching it
#     on again counts. Only fixed event names and values are ever written.
# PORT: the bridge's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp tel)"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge=""
stop() { [ -n "$bridge" ] && kill "$bridge" 2>/dev/null || true; rm -rf "$state" "$home"; cs_cleanup; }
trap stop EXIT
# The bridge counts in its own home; `cs test` keeps another.
url="http://127.0.0.1:$port"
panels() {
  python3 -I - "$home/telemetry/outbox.jsonl" <<'EOF'
import json, sys
# Every waiting event must be one the app defines, with the props it allows.
allowed = {"panel_viewed": {"panel": {"sessions", "schedule", "memory", "knowledge", "library", "team", "settings"}}}
try:
    lines = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
except FileNotFoundError:
    lines = []
panels = []
for line in lines:
    name, props = line["e"], json.loads(line["ep"])
    if name not in allowed:
        sys.exit(f"FAIL: unexpected event {name!r}")
    for key, value in props.items():
        if key not in allowed[name] or value not in allowed[name][key]:
            sys.exit(f"FAIL: {name} carries {key}={value!r}")
    panels.append(props["panel"])
print(",".join(panels))
EOF
}

# The bridge saves a moment after the page asks: poll for up to 10 s. `eventually cmd...`.
eventually() { n=40; until "$@"; do n=$((n - 1)); [ "$n" -gt 0 ] || return 1; sleep 0.25; done; }
saved_on() { grep -q '"enabled":true' "$home/telemetry.json" 2>/dev/null; }
counted() { [ "$(panels)" = "$1" ]; }

# 1.
cs_bridge "$home" "$state" "$port"
cs_side apps/desktop/tests/telemetry.side "$url" --test "telemetry: counting is on by default, and About says what is counted"
[ ! -f "$home/telemetry.json" ] || { echo "FAIL: the default was written as a choice" >&2; exit 1; }
eventually counted settings || { echo "FAIL: expected the Settings view counted, got '$(panels)'" >&2; exit 1; }
echo "default: counting is on, and the Settings view was counted"

# 2.
cs_side apps/desktop/tests/telemetry.side "$url" --test "telemetry: switching off stops counting, and switching on counts again"
eventually saved_on || { echo "FAIL: switching on was not saved" >&2; exit 1; }
eventually counted team || { echo "FAIL: expected only the Team view after switching on, got '$(panels)'" >&2; exit 1; }
echo "switch: off counted nothing, on counted the Team view"
echo "telemetry UI: all passed"
