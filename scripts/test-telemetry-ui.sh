#!/bin/sh
# End-to-end test of the Mac app's usage counts (apps/desktop/tests/telemetry.side),
# with the real UI served by the test bridge, in a data folder of its own:
#  1. They are off until the person turns them on, even where the old on-by-default
#     switch saved "enabled": nothing is written, and About says so
#     (tests/manual/telemetry-opt-in.md).
#  2. Turned on, opening Team is counted. Only fixed event names and values are written.
#  3. Turned off again, the counts waiting and the install ID are gone.
# PORT: the bridge's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp tel)"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
# What the old on-by-default Settings switch saved: not an opt-in.
echo '{"enabled":true}' > "$home/telemetry.json"
bridge=""
stop() { [ -n "$bridge" ] && { kill "$bridge" 2>/dev/null || true; wait "$bridge" 2>/dev/null || true; }; rm -rf "$state" "$home" 2>/dev/null || true; cs_cleanup; }
trap stop EXIT
# The bridge counts in its own home; `cs test` keeps another.
url="http://127.0.0.1:$port"
panels() {
  python3 -I - "$home/telemetry/outbox.jsonl" <<'EOF' | tr -d '\r'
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
counted() { [ "$(panels)" = "$1" ]; }

# 1.
cs_bridge "$home" "$state" "$port"
cs_side apps/desktop/tests/telemetry.side "$url" --test "telemetry: off by default, and About says so"
sleep 2 # longer than the bridge takes to save a count
[ ! -e "$home/telemetry" ] || { echo "FAIL: counted before anyone turned it on: '$(panels)'" >&2; exit 1; }
echo "off by default: nothing was written"

# 2.
cs_side apps/desktop/tests/telemetry.side "$url" --test "telemetry: turned on, opening Team is counted"
eventually counted team || { echo "FAIL: expected Team counted, got '$(panels)'" >&2; exit 1; }
echo "turned on: Team was counted"

# 3.
cs_side apps/desktop/tests/telemetry.side "$url" --test "telemetry: turned off again"
gone() { [ ! -e "$home/telemetry/outbox.jsonl" ] && [ ! -e "$home/telemetry/install-id" ]; }
eventually gone || { echo "FAIL: counts are kept after turning them off" >&2; exit 1; }
echo "turned off: the counts are gone"
echo "telemetry UI: all passed"
