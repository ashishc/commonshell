#!/bin/sh
# Checks that commits and pushes to main are blocked, by the git hooks
# (scripts/git-hooks) and by the Claude Code hook (scripts/agent-hooks), and that
# the branch → push flow a pull request needs still works. Uses a scratch repo.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
hook="$root/scripts/agent-hooks/no-direct-commit.py"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fail=0
ok()  { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; fail=1; }

export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
git init -q --bare -b main "$tmp/origin.git"
git init -q -b main "$tmp/repo"
cd "$tmp/repo"
git config core.hooksPath "$root/scripts/git-hooks"
git commit -q --allow-empty --no-verify -m seed   # the repo's first commit, before the rule
git remote add origin "$tmp/origin.git"
git push -q --no-verify origin main

# git hooks
echo a > a
git add a
if git commit -q -m direct 2>"$tmp/err"; then bad "git: commit on main"; else
  grep -q "pull request" "$tmp/err" && ok "git: commit on main blocked, points to a PR" || bad "git: message"; fi
git switch -q -c topic
git commit -q -m change && ok "git: commit on a branch" || bad "git: commit on a branch"
git push -q origin topic 2>/dev/null && ok "git: push a branch" || bad "git: push a branch"
if git push -q origin topic:main 2>"$tmp/err"; then bad "git: push topic:main"; else ok "git: push to main blocked"; fi
[ "$(git -C "$tmp/origin.git" rev-list --count main)" = 1 ] && ok "git: origin main unchanged" || bad "git: origin main changed"

# Claude Code hook: exit 2 blocks, 0 allows.
agent() { # $1 expected exit, $2 command, $3 cwd
  printf '%s' "{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":$(printf '%s' "$2" | python3 -I -c 'import json,sys;print(json.dumps(sys.stdin.read()))')},\"cwd\":\"$3\"}" \
    | python3 -I "$hook" 2>"$tmp/err" && got=0 || got=$?
  if [ "$got" = "$1" ]; then ok "agent($1): $2"; else bad "agent: '$2' exited $got, wanted $1"; fi
}
git switch -q main
agent 2 "git commit -m x" "$tmp/repo"
agent 2 "git add . && git commit -am 'x'" "$tmp/repo"
agent 2 "cd $tmp/repo && git commit -m x" "/"
agent 2 "git -C $tmp/repo commit -m x" "/"
agent 2 "git push" "$tmp/repo"
agent 2 "git push origin main" "$tmp/repo"
agent 2 "git push origin HEAD" "$tmp/repo"
agent 2 "git push --all origin" "$tmp/repo"
agent 2 "git push -u origin topic:refs/heads/main" "$tmp/repo"
agent 2 "git push -f origin +main" "$tmp/repo"
grep -q "gh pr create" "$tmp/err" && ok "agent: message points to a PR" || bad "agent: message"
agent 0 "git status && git log --oneline -3" "$tmp/repo"
agent 0 "git switch -c fix && git commit -m x" "$tmp/repo"
agent 0 "git checkout -b fix; git push -u origin fix" "$tmp/repo"
agent 0 "echo 'git commit on main is not allowed'" "$tmp/repo"
git switch -q topic
agent 0 "git commit -m x" "$tmp/repo"
agent 0 "git push -u origin topic" "$tmp/repo"
agent 0 "git push" "$tmp/repo"
agent 2 "git push origin topic:main" "$tmp/repo"
agent 0 "gh pr create --fill" "$tmp/repo"

[ $fail = 0 ] && echo "all passed" || exit 1
