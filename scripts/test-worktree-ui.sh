#!/bin/sh
# End-to-end test of worktree sessions (apps/desktop/tests/worktree.side): the real UI served
# by the test bridge, a stand-in `claude`, a throwaway git repo, and HOME pointed at a temp
# folder so the worktree is made there. Runs in its own browser, not the shared one.
# CS: the cs binary to run the test (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
tmp="$(mktemp -d)"
trap 'kill $bridge 2>/dev/null; rm -rf "$tmp"' EXIT
mkdir -p "$tmp/home/.commonshell" "$tmp/state" "$tmp/shop"
git -C "$tmp/shop" init -q -b main
git -C "$tmp/shop" -c user.email=t@example.com -c user.name=T commit -q --allow-empty -m start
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
cat > "$tmp/state/sessions.json" <<JSON
{"settings": {"mode": "chat", "default_cwd": "$tmp/shop", "claude_path": "$tmp/claude"}}
JSON
(HOME="$tmp/home" COMMONSHELL_HOME="$tmp/home/.commonshell" exec target/debug/examples/bridge apps/desktop/dist "$tmp/state" 4872) > "$tmp/bridge.log" 2>&1 &
bridge=$!
for _ in $(seq 1 40); do grep -q "bridge on" "$tmp/bridge.log" 2>/dev/null && break; sleep 0.25; done
"$CS" test --side apps/desktop/tests/worktree.side --no-visual --no-reflect
# On disk: a second worktree of the repo, on its own branch, made under the temp home.
git -C "$tmp/shop" worktree list | grep -q "$tmp/home/.commonshell/worktrees/shop/" || { echo "no worktree on disk" >&2; git -C "$tmp/shop" worktree list >&2; exit 1; }
git -C "$tmp/shop" branch --list 'cs/*' | grep -q 'cs/' || { echo "no cs/ branch" >&2; exit 1; }
test -z "$(git -C "$tmp/shop" status --porcelain)" || { echo "the repo's own status changed" >&2; exit 1; }
echo "worktree UI: all passed"
