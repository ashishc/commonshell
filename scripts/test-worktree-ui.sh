#!/bin/sh
# End-to-end test of worktree sessions (apps/desktop/tests/worktree.side): the real UI served
# by the test bridge, a stand-in `claude`, a throwaway git repo, and HOME pointed at a temp
# folder so the worktree is made there. PORT: the bridge's port (default: a free one).
# See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
tmp="$(cs_tmp wt)"
tmp="$(cs_path "$(cd "$tmp" && pwd -P)")"
bridge=""
trap 'kill $bridge 2>/dev/null || true; wait $bridge 2>/dev/null || true; rm -rf "$tmp" 2>/dev/null || true; cs_cleanup' EXIT
mkdir -p "$tmp/home/.commonshell" "$tmp/state" "$tmp/shop"
git -C "$tmp/shop" init -q -b main
git -C "$tmp/shop" -c user.email=t@example.com -c user.name=T commit -q --allow-empty -m start
if cs_is_windows; then
  cat > "$tmp/fake-claude.py" <<'PY'
import sys
if len(sys.argv) > 1 and sys.argv[1] == "-p":
    for _ in sys.stdin:
        print('{"type":"system","subtype":"init"}', flush=True)
        print('{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}', flush=True)
        print('{"type":"result","is_error":false,"result":"ok","permission_denials":[]}', flush=True)
else:
    sys.stdin.readline()
PY
  printf '@python3 -I -u "%%~dp0fake-claude.py" %%*\r\n' > "$tmp/claude.cmd"
  claude_bin="$tmp/claude.cmd"
else
  cat > "$tmp/claude" <<'SH'
#!/bin/sh
case "$1" in
  -p) while IFS= read -r line; do
        echo '{"type":"system","subtype":"init"}'
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}'
        echo '{"type":"result","is_error":false,"result":"ok","permission_denials":[]}'
      done ;;
  *) read -r line ;;
esac
SH
  chmod +x "$tmp/claude"
  claude_bin="$tmp/claude"
fi
cat > "$tmp/state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$tmp/shop", "claude_path": "$claude_bin"}}
JSON
cs_bridge "$tmp/home/.commonshell" "$tmp/state" "$port" HOME="$tmp/home"
cs_side apps/desktop/tests/worktree.side "http://127.0.0.1:$port" || { tail -40 "$tmp/state/bridge.log"; exit 1; }
# On disk: a second worktree of the repo, on its own branch, made under the temp home.
git -C "$tmp/shop" worktree list | grep -qi "$tmp/home/.commonshell/worktrees/shop/" || { echo "no worktree on disk" >&2; git -C "$tmp/shop" worktree list >&2; exit 1; }
git -C "$tmp/shop" branch --list 'cs/*' | grep -q 'cs/' || { echo "no cs/ branch" >&2; exit 1; }
test -z "$(git -C "$tmp/shop" status --porcelain)" || { echo "the repo's own status changed" >&2; exit 1; }
echo "worktree UI: all passed"
