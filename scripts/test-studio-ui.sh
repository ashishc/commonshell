#!/bin/sh
# End-to-end test of Game Studio (apps/desktop/tests/studio.side; cases in
# apps/desktop/tests/manual/game-studio.md), with the real UI and backend served
# by the test bridge over an empty Studio folder of its own and game-studio's
# real `gs` (GS_BIN, else gs on PATH, else ~/game-studio/target/*/gs; exit 77
# without one). Between steps the script plays the agent by editing game.toml.
# PORT: the bridge's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
gs="${GS_BIN:-$(command -v gs || true)}"
for g in "$HOME/game-studio/target/release/gs" "$HOME/game-studio/target/debug/gs"; do
  [ -z "$gs" ] && [ -x "$g" ] && gs="$g"
done
[ -n "$gs" ] || { echo "skip: no gs (build it in game-studio: cargo build -p gs-cli)"; exit 77; }
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp st)" games="$(cs_tmp games)"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge=""
stop() { [ -n "$bridge" ] && kill "$bridge" 2>/dev/null || true; rm -rf "$state" "$home" "$games"; cs_cleanup; }
trap stop EXIT
cs_bridge "$home" "$state" "$port" CS_STUDIO_ROOT="$games" GS_BIN="$gs"
url="http://127.0.0.1:$port"
toml="$games/Steel Yard/game.toml"

cs_side apps/desktop/tests/studio.side "$url" --test "STUDIO-1 no games: it opens on Your games"
cs_side apps/desktop/tests/studio.side "$url" --test "STUDIO-2 start a game from a template"
cs_side apps/desktop/tests/studio.side "$url" --test "STUDIO-3 change a setting by hand"
grep -q '^count = 9' "$toml" || { echo "FAIL: game.toml has no count = 9" >&2; exit 1; }
grep -q '^# Arena shooter' "$toml" || { echo "FAIL: game.toml lost its comments" >&2; exit 1; }
# The agent's edit, made outside the app.
sed -i.bak 's/^speed = 3.0/speed = 5.0/' "$toml" && rm "$toml.bak"
cs_side apps/desktop/tests/studio.side "$url" --test "STUDIO-4 the agent's change is marked, seen and undone"
grep -q '^speed = 3.0' "$toml" || { echo "FAIL: undo didn't put speed = 3.0 back" >&2; exit 1; }
echo "studio UI: all passed"
