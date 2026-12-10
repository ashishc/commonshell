#!/bin/sh
# Checks scripts/prune-build-output.mjs on made-up folders: only a stale Cargo
# target/ goes; sources, fresh, tracked, symlinked and unrecognised ones stay.
set -eu
S="$(cd "$(dirname "$0")" && pwd)/prune-build-output.mjs"
T=$(mktemp -d /tmp/cs-prune.XXXXXX)
trap 'rm -rf "$T"' EXIT
cd "$T"

mk() { mkdir -p "$1/target/debug/deps"; touch "$1/Cargo.toml"
  echo "Signature: 8a477f597d28d172789f06886806bc55" > "$1/target/CACHEDIR.TAG"
  echo x > "$1/target/debug/deps/a"; }
old() { find "$1/target" -exec touch -h -t 202001010000 {} +; }

for r in stale fresh tracked symlinked nocargo notag; do mkdir -p "$r"; git -C "$r" init -q; done
mk stale; mkdir stale/src; echo keep > stale/src/main.rs; old stale
mk fresh
mk tracked; git -C tracked add -f target/debug/deps/a; old tracked
mk nogit; old nogit
mkdir -p real/target; touch symlinked/Cargo.toml; ln -s "$T/real/target" symlinked/target
mk nocargo; rm nocargo/Cargo.toml; old nocargo
mk notag; rm notag/target/CACHEDIR.TAG; old notag

CI= CS_PRUNE_ROOTS="$T" node "$S" --dry-run >/dev/null
[ -d stale/target ] || { echo "FAIL: --dry-run deleted something" >&2; exit 1; }
CI=1 CS_PRUNE_ROOTS="$T" node "$S"
[ -d stale/target ] || { echo "FAIL: ran under CI" >&2; exit 1; }

CI= CS_PRUNE_ROOTS="$T" node "$S"
fail=0
[ ! -e stale/target ] || { echo "FAIL: stale target/ kept" >&2; fail=1; }
[ "$(cat stale/src/main.rs)" = keep ] || { echo "FAIL: source touched" >&2; fail=1; }
for d in fresh tracked nogit symlinked nocargo notag; do
  [ -e "$d/target" ] || { echo "FAIL: $d/target deleted" >&2; fail=1; }
done
[ -d real/target ] || { echo "FAIL: symlink followed" >&2; fail=1; }
[ $fail = 0 ] && echo "prune-build-output: ok"
exit $fail
