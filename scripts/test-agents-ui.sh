#!/bin/sh
# End-to-end test of other coding agents in the app (apps/desktop/tests/agents.side):
# the real UI served by the test bridge, a chat tab running a stand-in ACP agent
# (pf-session's test binary in agent mode, see crates/pf-session/src/acp_tests.rs).
# PF: the pf binary to run the test (default target/debug/pf).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
PF="${PF:-$root/target/debug/pf}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p pf-session --example bridge
agent="$(cargo test -p pf-session --lib --no-run 2>&1 | sed -n 's/.*Executable unittests src\/lib.rs (\(.*\))/\1/p' | tail -1)"
[ -x "$root/$agent" ] && agent="$root/$agent"
[ -x "$agent" ] || { echo "no pf-session test binary" >&2; exit 1; }
state="$(mktemp -d)" work="$(mktemp -d)"
mkdir "$work/.git" # a git project: edits there can be undone (grade G1)
mkdir "$work-untrusted" # a folder never trusted (the refusal test)
trap 'kill $bridge 2>/dev/null; rm -rf "$state" "$work" "$work-untrusted"' EXIT
cat > "$state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$work", "engines": [{"id": "fake", "label": "Fake agent",
  "acp": ["/usr/bin/env", "PF_FAKE_ACP_AGENT=1", "$agent", "--exact", "acp_tests::fake_acp_agent", "--nocapture", "--quiet"]}]}}
JSON
(exec target/debug/examples/bridge apps/desktop/dist "$state" 4871) > "$state/bridge.log" 2>&1 &
bridge=$!
for _ in $(seq 1 40); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
for t in "agents: pick another agent, trust the folder, chat, approve its edit" "agents: balanced grading lets a project edit through" \
  "agents: refusing to trust a folder doesn't start the agent" \
  "agents: a closed agent session stays in Sessions history"; do
  "$PF" test --side apps/desktop/tests/agents.side --test "$t" --shared-browser --no-visual --no-reflect
done
test "$(cat "$work/hello.txt")" = "hi there"
echo "agents UI: all passed"
