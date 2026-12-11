#!/bin/sh
# The Team panel and the phone's Team screen with one person, on this Mac only
# (tests/commonshell/team-panel.side; cases in apps/desktop/tests/manual/team-panel.md):
# start screens, create a team, library add and search, backup and recovery key, the
# phone's view of the same team, then leave. The harness page (tests/harness/team.html
# on Vite) calls `cs team api` on a fresh profile through tests/harness/team-bridge.mjs.
# Nothing here invites, joins or syncs: those open a peer-to-peer endpoint on all
# interfaces and are in scripts/test-team-ui.sh (--with-network).
# VITE_URL: a running Vite dev server (default: start one). TEAM_BRIDGE_PORT: default a
# free one. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
[ -n "${CS_PREBUILT:-}" ] || cargo build -q -p cs-cli --bin cs
tmp="$(cs_tmp tp)"
profile="$tmp/alice" src="$tmp/src" drive="$tmp/drive"
mkdir -p "$profile" "$src" "$drive"
printf '[sync]\ndevice_name = "alice-mac"\nrelay = false\n' > "$profile/config.toml"
printf '/// Retries a failed webhook delivery three times with exponential backoff.\nfn retry_webhook() {}\n' > "$src/retry.rs"
printf '# Payments service\n' > "$src/README.md"
bridge=""
trap 'kill $bridge $vite 2>/dev/null || true; wait $bridge $vite 2>/dev/null || true; rm -rf "$tmp" 2>/dev/null || true; cs_cleanup' EXIT
cs_vite

port="$(cs_port TEAM_BRIDGE_PORT)"
(export COMMONSHELL_HOME="$profile" CS_MEMORY_HOME="$profile/memory" CS_BIN="$CS" TEAM_BRIDGE_PORT="$port"
  exec node "$root/apps/desktop/tests/harness/team-bridge.mjs") > "$tmp/bridge.log" 2>&1 &
bridge=$!
cs_wait_log "$tmp/bridge.log" "team bridge on" 10

sed -e "s#bridge=4891#bridge=$port#g" -e "s#/tmp/cs-ui-src#$src#" -e "s#/tmp/cs-ui-backup#$drive#g" \
  tests/commonshell/team-panel.side > "$tmp/team-panel.side"
cs_side "$tmp/team-panel.side" "$VITE_URL" || { tail -20 "$tmp/bridge.log"; exit 1; }
echo "team panel UI: all passed"
