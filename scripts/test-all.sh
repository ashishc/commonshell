#!/bin/sh
# Every UI and end-to-end suite, built once and run in parallel, then a summary table.
#
#   scripts/test-all.sh [-j N] [--with-agents] [--with-network] [--android] [--ios] [--only PATTERN]
#
# - Builds once: the phone web app (and its wasm link), the desktop UI, `cs` and the
#   test bridge. Starts one Vite dev server for the harness pages (tests/harness/*.html).
# - Every suite gets its own data folder (COMMONSHELL_HOME) and free ports, so suites
#   run side by side (-j N at a time, default 6) and never touch the person's own
#   Commonshell, its live socket or its microbrowser. Everything listens on 127.0.0.1.
# - By default: the bridge suites (scripts/test-*-ui.sh and friends) and the harness
#   .side files, all headless (--target remote is under --with-network). Opt in to the rest:
#     --with-agents   real Claude Code and Kiro (uses a little quota): mode switch
#     --with-network  suites that need the internet or open a peer-to-peer endpoint on
#                     all interfaces: team, phone pairing (pwa.side)
#     --android/--ios Appium on a booted emulator/simulator (skipped without Appium
#                     at $APPIUM, default http://127.0.0.1:4723, or without a device)
# - tests/experiments/ is never run. A suite that exits 77 is reported as skipped.
# - Logs: $CS_LOGS (default a temp folder, printed at the end).
set -eu
cd "$(dirname "$0")/.."
root="$(pwd)"
jobs_max=6 agents="" network="" android="" ios="" only="" fail_on_skip=""
while [ $# -gt 0 ]; do
  case "$1" in
    -j) jobs_max="$2"; shift ;;
    -j*) jobs_max="${1#-j}" ;;
    --with-agents) agents=1 ;;
    --with-network) network=1 ;;
    --android) android=1 ;;
    --ios) ios=1 ;;
    --only) only="$2"; shift ;;
    --fail-on-skip) fail_on_skip=1 ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift
done

now() { python3 -I -c 'import time; print(f"{time.time():.2f}")' | tr -d '\r'; }
start_all="$(now)"
. scripts/lib.sh # our own data folder, chromedriver on PATH, cs_port, cs_vite
logs="$(cs_path "${CS_LOGS:-$(mktemp -d "$CS_TMP/cs-all.XXXXXX")}")"
mkdir -p "$logs"
vite=""
trap 'kill $vite 2>/dev/null || true; wait $vite 2>/dev/null || true; cs_cleanup' EXIT

# Harness pages that fail for reasons outside this suite (see tests/README.md): none now.
known_failing=""

# ---- Build once.
echo "building..."
b0="$(now)"
(cd apps/desktop && npm run pwa:build) > "$logs/build-pwa.log" 2>&1 || { tail -30 "$logs/build-pwa.log"; exit 1; }
(cd apps/desktop && npx vite build) > "$logs/build-ui.log" 2>&1 || { tail -30 "$logs/build-ui.log"; exit 1; }
cargo build -q -p cs-cli -p cs-session --bin cs --example bridge > "$logs/build-cargo.log" 2>&1 || { tail -30 "$logs/build-cargo.log"; exit 1; }
cargo test -q -p cs-session --lib --no-run >> "$logs/build-cargo.log" 2>&1 || { tail -30 "$logs/build-cargo.log"; exit 1; }
[ -n "$android" ] && { cargo test -q -p cs-core --test appium --no-run >> "$logs/build-cargo.log" 2>&1 || exit 1; }
cs_vite
echo "built in $(python3 -I -c "print(f'{$(now) - $b0:.0f}')" | tr -d '\r') s; harness pages on $VITE_URL"
export CS_PREBUILT=1 CS_ROOT="$root" VITE_URL

# ---- The suites: "name|command" (a script, or a .side file on the Vite server).
list="$logs/suites"
: > "$list"
add() { case "$1" in *"$only"*) echo "$1|$2" >> "$list" ;; esac; }
# The longest first, so the pool stays full (the opt-in ones are the longest).
[ -n "$ios" ] && add appium-ios "sh scripts/test-appium-ios.sh"
[ -n "$agents" ] && add mode-switch "sh scripts/test-mode-switch-ui.sh"
[ -n "$android" ] && add appium-android "sh scripts/test-appium-android.sh"
[ -n "$network" ] && { add team "sh scripts/test-team-ui.sh"; add pwa-pairing "sh scripts/test-pwa.sh"; add remote-browser "sh scripts/test-remote.sh"; }
add microbrowser "sh scripts/test-microbrowser-ui.sh"
add update-button "sh scripts/test-update-ui.sh"
add agents "sh scripts/test-agents-ui.sh"
add browser-led "sh scripts/test-browser-led-ui.sh"
add iframe-field "sh scripts/test-iframe-ui.sh"
add knowledge "sh scripts/test-knowledge-ui.sh"
add telemetry "sh scripts/test-telemetry-ui.sh"
add stale-build "sh scripts/test-stale-build.sh"
add pwa-network "node apps/desktop/scripts/check-pwa-network.mjs"
add pwa-update "sh scripts/test-pwa-update.sh"
add settings "sh scripts/test-settings-ui.sh"
add worktree "sh scripts/test-worktree-ui.sh"
add home-folder "sh scripts/test-home-folder-ui.sh"
add history "sh scripts/test-history-ui.sh"
add team-panel "sh scripts/test-team-panel-ui.sh"
add site "sh scripts/test-site-ui.sh"
for f in tests/commonshell/*.side apps/desktop/tests/phone-dark-mode.side apps/desktop/tests/phone-pairing.side \
  apps/desktop/tests/projects-fast.side apps/desktop/tests/tools-pin.side apps/desktop/tests/toolbar-tidy.side \
  apps/desktop/tests/light-contrast.side apps/desktop/tests/new-default.side apps/desktop/tests/new-menu-agents.side apps/desktop/tests/custom-commands.side \
  apps/desktop/tests/tool-groups.side apps/desktop/tests/md-tables.side apps/desktop/tests/phone-cli-chat.side apps/desktop/tests/phone-sessions-fast.side \
  apps/desktop/tests/no-agent-cli.side; do
  case "$f" in
    # Run by a script above, or need what this suite doesn't start (see tests/README.md).
    */pwa-update.side|*/pwa.side|*/iframe-field-check.side|*/team-panel.side|*/site-*.side|*/long-chat.side|*/pwa-memory-diag.side) continue ;;
  esac
  case " $known_failing " in *" $f "*) continue ;; esac
  add "$(basename "$f" .side)" "side $f"
done

# One suite, in the background: its own data folder, its log, then "status seconds".
run_one() {
  name="$1" cmd="$2"
  (
    unset COMMONSHELL_HOME CS_MEMORY_HOME cs_own_home
    t0="$(now)"
    set +e
    case "$cmd" in
      side\ *)
        home="$(cs_tmp h)"
        COMMONSHELL_HOME="$home" CS_MEMORY_HOME="$home/memory" \
          "$CS" test "$VITE_URL" --side "${cmd#side }" --target "$CS_TARGET" --no-visual --no-reflect
        rc=$?
        rm -rf "$home" 2>/dev/null || true
        ;;
      *) $cmd; rc=$? ;;
    esac
    case $rc in 0) st=pass ;; 77) st=skip ;; *) st=FAIL ;; esac
    echo "$st $(python3 -I -c "print(f'{$(now) - $t0:.1f}')" | tr -d '\r')" > "$logs/$name.status"
  ) > "$logs/$name.log" 2>&1 < /dev/null &
  pids="$pids $!"
}
# How many suites are still running (not counting the Vite server).
running() { n=0; for p in $pids; do kill -0 "$p" 2>/dev/null && n=$((n + 1)); done; echo $n; }
pids=""

# ---- Run them, -j at a time (polls, so it works in any sh).
total="$(wc -l < "$list" | tr -d ' ')"
echo "running $total suites, $jobs_max at a time; logs in $logs"
while IFS='|' read -r name cmd; do
  while [ "$(running)" -ge "$jobs_max" ]; do sleep 0.2; done
  run_one "$name" "$cmd"
done < "$list"
for p in $pids; do wait "$p" || true; done

# ---- Summary.
failed=0
skipped=0
printf '\n%-28s %-6s %8s\n' suite result seconds
printf '%-28s %-6s %8s\n' ---------------------------- ------ --------
while IFS='|' read -r name cmd; do
  if [ -f "$logs/$name.status" ]; then read -r st secs < "$logs/$name.status"; else st=FAIL secs=-; fi
  [ "$st" = FAIL ] && failed=$((failed + 1))
  [ "$st" = skip ] && skipped=$((skipped + 1))
  printf '%-28s %-6s %8s\n' "$name" "$st" "$secs"
done < "$list"
for f in $known_failing; do
  case "$(basename "$f" .side)" in *"$only"*) printf '%-28s %-6s %8s\n' "$(basename "$f" .side)" known -;; esac
done
printf '\n%s suites, %s failed, %s skipped; wall time %s s. Logs: %s\n' "$total" "$failed" "$skipped" \
  "$(python3 -I -c "print(f'{$(now) - $start_all:.0f}')" | tr -d '\r')" "$logs"
if [ "$failed" -gt 0 ] || { [ -n "$fail_on_skip" ] && [ "$skipped" -gt 0 ]; }; then
  while IFS='|' read -r name cmd; do
    if ! grep -q '^pass' "$logs/$name.status" 2>/dev/null; then
      if [ -n "$fail_on_skip" ] || ! grep -q '^skip' "$logs/$name.status" 2>/dev/null; then
        echo; echo "== $name (tail of $logs/$name.log)"; tail -15 "$logs/$name.log"
      fi
    fi
  done < "$list"
  [ -n "$fail_on_skip" ] && [ "$skipped" -gt 0 ] && echo "FAIL: $skipped suite(s) skipped (--fail-on-skip)" >&2
  exit 1
fi
