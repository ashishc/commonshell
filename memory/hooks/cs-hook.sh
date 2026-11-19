#!/bin/sh
# Claude Code hook wrapper for this repository: finds `cs` and never fails
# the session (a missing binary or stack just means no memory this time).
# Usage: cs-hook.sh session-start | prompt | session-end   (hook JSON on stdin)
CS="${CS_BIN:-$(command -v cs 2>/dev/null)}"
[ -n "$CS" ] && [ -x "$CS" ] || CS="${CLAUDE_PROJECT_DIR:-.}/target/debug/cs"
[ -x "$CS" ] || exit 0
exec "$CS" memory hook "$1"
