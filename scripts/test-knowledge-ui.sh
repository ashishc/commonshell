#!/bin/sh
# End-to-end test of Settings → Knowledge (apps/desktop/tests/knowledge.side),
# with the real UI served by the test bridge over a learning memory of its own:
#  1. Empty, it says how it fills in.
#  2. Seeded through the `cs` CLI (two projects, related learnings, a failure
#     with its why) and put to use by real recalls, it shows the counts, the
#     graph with its topics, filters, search and a lesson's details, and
#     links to Teams.
# PORT: the bridge's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp kn)"
mkdir -p "$home/memory"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
bridge=""
stop() { [ -n "$bridge" ] && { kill "$bridge" 2>/dev/null || true; wait "$bridge" 2>/dev/null || true; }; rm -rf "$state" "$home" 2>/dev/null || true; cs_cleanup; }
trap stop EXIT
# The bridge and the seeding share this home and memory; `cs test` keeps its own.
export CS_BRIDGE_MEMORY="$home/memory"
serve() {
  if [ -n "$bridge" ]; then kill "$bridge" 2>/dev/null; wait "$bridge" 2>/dev/null || true; fi
  cs_bridge "$home" "$state" "$port"
}
url="http://127.0.0.1:$port"

# 1.
serve
cs_side apps/desktop/tests/knowledge.side "$url" --test "knowledge: empty, it says how it fills in"

# 2.
mkdir -p "$state/webshop" "$state/api"
as() { COMMONSHELL_HOME="$home" CS_MEMORY_HOME="$home/memory" "$@"; }
r() { as "$CS" memory record --project "$1" --kind "$2" "$3" >/dev/null; }
r webshop environment "npm ci in the webshop needs the internal registry mirror; set NPM_CONFIG_REGISTRY first"
r webshop environment "The webshop's npm install hangs without the registry mirror; point npm at the mirror"
r webshop worked "Checkout tests pass reliably once the payment sandbox is mocked with the fake gateway"
r webshop decision "Chose Stripe Elements over a custom card form, to stay out of PCI scope"
r webshop worked "Checkout page loads twice as fast with the product images lazy loaded"
as "$CS" memory record --project webshop --kind failed --why "the CDN strips the Vary header, so cached pages mixed currencies" \
  --instead "cache per currency with a cookie in the cache key" "Caching the product pages at the CDN" >/dev/null
r api environment "The api's Postgres runs on port 5433 locally, not 5432"
r api decision "Chose cursor pagination for the orders endpoint; offsets were slow past page 100"
r api environment "Postgres migrations for the api run with sqlx migrate run from the api folder"
r api note "The orders endpoint is rate limited to 50 requests a second per key"
# Agents use them: recall in each project.
(cd "$state/webshop" && as "$CS" memory recall >/dev/null)
(cd "$state/api" && as "$CS" memory recall >/dev/null)
uses="$(python3 -I -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute("SELECT COUNT(*) FROM episode_uses").fetchone()[0])' "$home/memory/ledger.db" | tr -d '\r')"
[ "$uses" -gt 0 ] || { echo "FAIL: recall recorded no uses" >&2; exit 1; }
sed "s/__USES__/$uses/" apps/desktop/tests/knowledge.side > "$state/knowledge.side"
serve
cs_side "$state/knowledge.side" "$url" --test "knowledge: what the agents learned, as numbers and a graph"
echo "knowledge UI: all passed"
