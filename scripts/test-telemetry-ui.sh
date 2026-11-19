#!/bin/sh
# End-to-end test of the Mac app's usage counts (apps/desktop/tests/telemetry.side),
# with the real UI served by the test bridge, in a data folder of its own:
#  1. Counting is on by default: Settings counts, and About lists what is counted.
#  2. Switching it off stops counting (and clears what was waiting); switching it
#     on again counts. Only fixed event names and values are ever written.
# CS: the cs binary (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
state="$(mktemp -d)"
# Short: the bridge binds a socket in its home.
home="$HOME/.cs-tel-test-$$"
mkdir -p "$home"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge=""
stop() {
  [ -n "$bridge" ] && kill "$bridge" 2>/dev/null
  sleep 0.3
  rm -rf "$state" "$home"
}
trap stop EXIT
# The bridge uses this home; `cs test` keeps the real one, so the browser is shown in Commonshell.
serve() {
  [ -n "$bridge" ] && kill "$bridge" 2>/dev/null && sleep 0.3
  (COMMONSHELL_HOME="$home" exec target/debug/examples/bridge apps/desktop/dist "$state" 4871) > "$state/bridge.log" 2>&1 &
  bridge=$!
  for _ in $(seq 1 60); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
}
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

# 1.
serve
"$CS" test --side apps/desktop/tests/telemetry.side --test "telemetry: counting is on by default, and About says what is counted" --shared-browser --no-visual --no-reflect
[ ! -f "$home/telemetry.json" ] || { echo "FAIL: the default was written as a choice" >&2; exit 1; }
[ "$(panels)" = "settings" ] || { echo "FAIL: expected the Settings view counted, got '$(panels)'" >&2; exit 1; }
echo "default: counting is on, and the Settings view was counted"

# 2.
"$CS" test --side apps/desktop/tests/telemetry.side --test "telemetry: switching off stops counting, and switching on counts again" --shared-browser --no-visual --no-reflect
grep -q '"enabled":true' "$home/telemetry.json" || { echo "FAIL: switching on was not saved" >&2; exit 1; }
[ "$(panels)" = "team" ] || { echo "FAIL: expected only the Team view after switching on, got '$(panels)'" >&2; exit 1; }
echo "switch: off counted nothing, on counted the Team view"
echo "telemetry UI: all passed"
