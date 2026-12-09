#!/bin/sh
# Fails if a tracked file holds something that must not be published: real home
# paths, old or private product names, private dashboards, secrets, or closed-source
# files, and if it repeats a privacy claim that isn't true. Run it
# before publishing and in test-all.sh. Fake paths in fixtures use /Users/me or
# /Users/sam; anything else under /Users/ or /home/ is someone's real machine.
set -e
cd "$(dirname "$0")/.."
fail=0
check() {
  # $1: what it is, $2: pattern (extended regex, case-insensitive), then pathspecs to skip.
  what=$1 pattern=$2
  shift 2
  hits=$(git grep -n -I -i -E -e "$pattern" -- . ':!scripts/check-public.sh' "$@" || true)
  if [ -n "$hits" ]; then
    echo "check-public: $what" >&2
    echo "$hits" | cut -c1-200 >&2
    fail=1
  fi
}
# git grep can't exclude by match, so filter the allowed fake users here.
hits=$(git grep -n -I -E '/(Users|home)/[a-z][a-z0-9._-]*' -- . ':!scripts/check-public.sh' ':!Cargo.lock' ':!**/package-lock.json' \
  | grep -v -E '/(Users|home)/(me|sam|x|user|runner|you|alice|bob|someone|name|<[a-z]+>)([/"'"'"' `):,.]|$)' || true)
if [ -n "$hits" ]; then
  echo "check-public: a real home folder (fixtures use /Users/me or /Users/sam)" >&2
  echo "$hits" | cut -c1-200 >&2
  fail=1
fi
check "an old product name" 'hindwise|kiyaan|\bpf-(core|cli|session|web|sync|team|memory|remote|library)\b'
check "a private key or token" '-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----|sk-ant-[a-z0-9]|ghp_[A-Za-z0-9]{20}|AKIA[0-9A-Z]{16}' \
  ':!crates/cs-memory/src/secrets.rs' ':!crates/cs-memory/src/learnlog.rs'
# Files that stay out of the open-source repository: the Muse connector (closed source,
# kept in a repository of its own), internal notes, specs, research and experiments.
closed=$(git ls-files crates/cs-muse scripts/build-muse-extension.sh '*.mcpb' docs/open-source-validation.md docs/anthropic-letter-draft.md \
  specs docs/research tests/experiments tools/todo_sync.py)
if [ -n "$closed" ]; then
  echo "check-public: not for the public repository" >&2
  echo "$closed" >&2
  fail=1
fi
# Claims that aren't true: a relay is a server, and it often carries the traffic.
check "a false privacy claim" 'goes straight to your|connects straight to|straight between your|no (commonshell )?server in between|no account or server|there is no server|no server and no (account|hosted)' \
  ':!docs/research'
if [ "$fail" = 0 ]; then echo "check-public: nothing private found"; fi
exit $fail
