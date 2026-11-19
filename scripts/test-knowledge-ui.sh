#!/bin/sh
# End-to-end test of Settings → Knowledge (apps/desktop/tests/knowledge.side),
# with the real UI served by the test bridge over a learning memory of its own:
#  1. Empty, it says how it fills in.
#  2. Seeded through the `cs` CLI (two projects, related learnings, a failure
#     with its why) and put to use by real recalls, it shows the counts, the
#     graph with its topics, filters, search and a lesson's details, and
#     links to Teams.
# CS: the cs binary (default target/debug/cs).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
(cd apps/desktop && npx vite build >/dev/null)
cargo build -q -p cs-session --example bridge
state="$(mktemp -d)"
# Short: the bridge binds a socket in its home.
home="$HOME/.cs-kn-test-$$"
mkdir -p "$home/memory"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge=""
stop() {
  [ -n "$bridge" ] && kill "$bridge" 2>/dev/null
  sleep 0.3
  rm -rf "$state" "$home"
}
trap stop EXIT
# The bridge and the seeding use this home; `cs test` keeps the real one, so
# the tests run in the browser shown in Commonshell.
export CS_MEMORY_HOME="$home/memory" GRAPHITI_MCP_URL=http://127.0.0.1:9/mcp
serve() {
  [ -n "$bridge" ] && kill "$bridge" 2>/dev/null && sleep 0.3
  (COMMONSHELL_HOME="$home" exec target/debug/examples/bridge apps/desktop/dist "$state" 4871) > "$state/bridge.log" 2>&1 &
  bridge=$!
  for _ in $(seq 1 60); do grep -q "bridge on" "$state/bridge.log" 2>/dev/null && break; sleep 0.25; done
}

# 1.
serve
"$CS" test --side apps/desktop/tests/knowledge.side --test "knowledge: empty, it says how it fills in" --shared-browser --no-visual --no-reflect

# 2.
mkdir -p "$state/webshop" "$state/api"
r() { COMMONSHELL_HOME="$home" "$CS" memory record --project "$1" --kind "$2" "$3" >/dev/null; }
r webshop environment "npm ci in the webshop needs the internal registry mirror; set NPM_CONFIG_REGISTRY first"
r webshop environment "The webshop's npm install hangs without the registry mirror; point npm at the mirror"
r webshop worked "Checkout tests pass reliably once the payment sandbox is mocked with the fake gateway"
r webshop decision "Chose Stripe Elements over a custom card form, to stay out of PCI scope"
r webshop worked "Checkout page loads twice as fast with the product images lazy loaded"
COMMONSHELL_HOME="$home" "$CS" memory record --project webshop --kind failed --why "the CDN strips the Vary header, so cached pages mixed currencies" \
  --instead "cache per currency with a cookie in the cache key" "Caching the product pages at the CDN" >/dev/null
r api environment "The api's Postgres runs on port 5433 locally, not 5432"
r api decision "Chose cursor pagination for the orders endpoint; offsets were slow past page 100"
r api environment "Postgres migrations for the api run with sqlx migrate run from the api folder"
r api note "The orders endpoint is rate limited to 50 requests a second per key"
# Agents use them: recall in each project.
(cd "$state/webshop" && COMMONSHELL_HOME="$home" "$CS" memory recall >/dev/null)
(cd "$state/api" && COMMONSHELL_HOME="$home" "$CS" memory recall >/dev/null)
uses="$(sqlite3 "$home/memory/ledger.db" 'SELECT COUNT(*) FROM episode_uses')"
[ "$uses" -gt 0 ] || { echo "FAIL: recall recorded no uses" >&2; exit 1; }
sed "s/__USES__/$uses/" apps/desktop/tests/knowledge.side > "$state/knowledge.side"
serve
"$CS" test --side "$state/knowledge.side" --test "knowledge: what the agents learned, as numbers and a graph" --shared-browser --no-visual --no-reflect
echo "knowledge UI: all passed"
