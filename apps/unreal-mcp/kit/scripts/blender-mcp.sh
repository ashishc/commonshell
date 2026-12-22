#!/bin/sh
# Blender for agents: `bridge` runs Blender's side, `server` is the MCP server.
#
# The bridge runs any Python it is sent and has no password, so it gets its own
# Blender profile, listens on localhost only and (on a Mac) can't reach the internet.
set -eu
HOME_DIR="${GAMEDEV_HOME:-$HOME/.commonshell/gamedev}"
PORT="${BLENDER_MCP_PORT:-9876}"
export BLENDER_USER_RESOURCES="$HOME_DIR/blender-profile"

case "${1:-}" in
  bridge)
    set -- blender --background --online-mode --command blender_mcp --host localhost --port "$PORT"
    [ -n "${DRY_RUN:-}" ] && { echo "$BLENDER_USER_RESOURCES $*"; exit 0; }
    if [ ! -d "$BLENDER_USER_RESOURCES/extensions/user_default/mcp" ]; then
      mkdir -p "$BLENDER_USER_RESOURCES"
      blender --command extension install-file -r user_default -e "$HOME_DIR"/tools/mcp-1.0.3.zip
    fi
    if command -v sandbox-exec >/dev/null; then
      exec sandbox-exec -p '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))(allow network-outbound (remote ip "localhost:*"))' "$@"
    fi
    echo "warning: no sandbox-exec here, so Blender can reach the internet" >&2
    exec "$@" ;;
  server)
    export BLENDER_MCP_HOST=localhost BLENDER_MCP_PORT="$PORT"
    exec "$HOME_DIR/tools/blender-mcp-venv/bin/blender-mcp" ;;
  *) echo "usage: blender-mcp.sh bridge|server" >&2; exit 2 ;;
esac
