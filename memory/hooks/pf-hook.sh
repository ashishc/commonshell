#!/bin/sh
# Claude Code hook wrapper for this repository: finds `pf` and never fails
# the session (a missing binary or stack just means no memory this time).
# Usage: pf-hook.sh session-start | prompt | session-end   (hook JSON on stdin)
PF="${PF_BIN:-$(command -v pf 2>/dev/null)}"
[ -n "$PF" ] && [ -x "$PF" ] || PF="${CLAUDE_PROJECT_DIR:-.}/target/debug/pf"
[ -x "$PF" ] || exit 0
exec "$PF" memory hook "$1"
