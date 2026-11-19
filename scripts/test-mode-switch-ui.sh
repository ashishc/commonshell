#!/bin/sh
# End-to-end test of switching Settings → Mode from Terminal to Chat with the real
# agents (apps/desktop/tests/mode-switch.side): a Claude Code tab and a Kiro tab
# start in terminal mode in a trusted folder, the mode switches to chat, and both
# keep going and answer. Needs `claude` and `kiro-cli` logged in (uses a little quota).
# PF: the pf binary to run the test (default target/debug/pf).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
PF="${PF:-$root/target/debug/pf}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p pf-session --example bridge
state="$(mktemp -d)" work="$(mktemp -d)"
work="$(cd "$work" && pwd -P)"
trap 'kill $bridge 2>/dev/null; rm -rf "$state" "$work"' EXIT
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "terminal", "default_cwd": "$work", "auto_titles": false}}
JSON
printf '["%s"]\n' "$work" > "$state/trusted-folders.json"
(exec target/debug/examples/bridge apps/desktop/dist "$state" 4872) > "$state/bridge.log" 2>&1 &
bridge=$!
for _ in $(seq 1 40); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
"$PF" test --side apps/desktop/tests/mode-switch.side --shared-browser --no-visual --no-reflect || { tail -40 "$state/bridge.log"; exit 1; }
echo "mode switch UI: all passed"
