#!/bin/sh
# End-to-end test of the Team panel (apps/desktop/tests/team.side) in a real
# browser, with two throwaway teammates on this machine (relays off):
#   Alice drives the panel (tests/harness/team.html on the Vite dev server, its
#   calls going to `cs team api` through tests/harness/team-bridge.mjs); Bob is
#   the `cs` CLI. Then Carol, on a fresh profile, restores the team from Alice's
#   encrypted backup.
# Note: `cs team listen` opens a peer-to-peer endpoint on all interfaces (relays
# off), so scripts/test-all.sh runs this only with --with-network.
# VITE_URL: a running Vite dev server (default: start one). TEAM_BRIDGE_PORT,
# HANDOFF_PORT: default free ones. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
tmp="$(cs_tmp team)"
alice="$tmp/alice" bob="$tmp/bob" carol="$tmp/carol" drive="$tmp/drive" src="$tmp/src"
for d in "$alice" "$bob" "$carol"; do
  mkdir -p "$d"
  printf '[sync]\ndevice_name = "%s"\nrelay = false\n' "$(basename "$d")-mac" > "$d/config.toml"
done
mkdir -p "$src"
printf '/// Retries a failed webhook delivery three times with exponential backoff.\nfn retry_webhook() {}\n' > "$src/retry.rs"
printf '# Payments service\n' > "$src/README.md"
pids=""
trap 'kill $pids $vite $handoff 2>/dev/null || true; wait 2>/dev/null; rm -rf "$tmp"; cs_cleanup' EXIT
handoff=""
cs_vite

# Wait until a background `cs team listen` is online (its log says so).
online() { cs_wait_log "$1" "^Listening" 30; }
# As one teammate: `as alice cs ...`.
as() { who="$1"; shift; COMMONSHELL_HOME="$tmp/$who" CS_MEMORY_HOME="$tmp/$who/memory" "$@"; }
# The same in the background, as its own process (so killing $! stops it): `bg log alice cmd...`.
bg() {
  log="$1" who="$2"; shift 2
  (export COMMONSHELL_HOME="$tmp/$who" CS_MEMORY_HOME="$tmp/$who/memory"; exec "$@") > "$log" 2>&1 &
  pids="$pids $!"
}
team_port="$(cs_port TEAM_BRIDGE_PORT)"
bridge() {
  bg "$tmp/bridge-$1.log" "$1" env CS_BIN="$CS" TEAM_BRIDGE_PORT="$team_port" node "$root/apps/desktop/tests/harness/team-bridge.mjs"
  bridge_pid=$!
  cs_wait_log "$tmp/bridge-$1.log" "team bridge on" 10
}
# Tests hand values (invite link, recovery key) to the shell through this.
cs_handoff "$tmp/hand"
handed="$tmp/hand/handed"

run() { cs_side "$1" "$VITE_URL" --test "$2"; }
# The library test adds this folder; the backup test backs up to this one.
sed -e "s#/tmp/cs-ui-src#$src#" -e "s#/tmp/cs-ui-backup#$drive#" -e "s#127.0.0.1:4892#127.0.0.1:$handoff_port#g" \
  -e "s#/tests/harness/team.html#/tests/harness/team.html?bridge=$team_port#g" apps/desktop/tests/team.side > "$tmp/team.side"
side="$tmp/team.side"

bridge alice
run "$side" "team: start screen asks for a name, a team name or a link"
run "$side" "team: create and invite"
link="$(cat "$handed")"
run "$side" "team: library add, list and search"

# Bob joins with the link the panel made (Alice online), and shares a learning.
bg "$tmp/alice-listen.log" alice "$CS" team listen --every 3600
listen=$!
online "$tmp/alice-listen.log"
as bob "$CS" team join "$link" --as Bob
# Joining brought the library along: Bob reads a file, fetched from Alice.
as bob "$CS" library read payments retry.rs | grep -q "fn retry_webhook"
kill $listen
# A learning Alice gets when she presses Sync now in the panel.
as bob "$CS" memory record --space team --kind failed --why "the sandbox blocks port 443" \
  --instead "use the local mirror" "npm install inside the build sandbox" > /dev/null
bg "$tmp/bob-listen.log" bob "$CS" team listen --every 3600
online "$tmp/bob-listen.log"
rm -f "$handed"
run "$side" "team: teammate joined, roles, sync and remove"
as alice "$CS" memory episodes | grep -q "Bob .*npm install inside the build sandbox"
run "$side" "team: backup on, and the recovery key"
key="$(cat "$handed")"

# Carol, on a new Mac, restores from Alice's backup folder through the panel.
kill "$bridge_pid"; wait "$bridge_pid" 2>/dev/null || true
bridge carol
sed -e "s#__DIR__#$drive#" -e "s#__KEY__#$key#" -e "s#/tests/harness/team.html#/tests/harness/team.html?bridge=$team_port#g" \
  apps/desktop/tests/team-restore.template.side > "$tmp/restore.side"
run "$tmp/restore.side" "team: restore on a new Mac"
as carol "$CS" memory episodes | grep -q "npm install inside the build sandbox"
echo "team UI: all passed"
