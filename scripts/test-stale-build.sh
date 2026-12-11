#!/bin/sh
# The phone app after a redeploy (apps/desktop/tests/phone-stale-build.side; cases in
# apps/desktop/tests/manual/phone-stale-build.md): a copy of the built app served like
# Cloudflare Pages; a screen's chunk is removed from the copy (as a new deploy renames
# it), then put back. dist-pwa itself is never changed.
# PORT, INSPECTOR_PORT: default free ones. CS_PREBUILT=1 skips the build. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
[ -n "${CS_PREBUILT:-}" ] || (cd apps/desktop && npm run pwa:build >/dev/null)
port="$(cs_port PORT)" inspector="$(cs_port INSPECTOR_PORT)"
tmp="$(cs_tmp stale)"
cp -R apps/desktop/dist-pwa "$tmp/site"
mkdir "$tmp/held"
# From the temp folder, so wrangler's own files (.wrangler/) land there too.
wrangler_js="$root/memory/worker/node_modules/wrangler/bin/wrangler.js"
if [ -f "$wrangler_js" ]; then
  (cd "$tmp" && WRANGLER_SEND_METRICS=false exec node "$wrangler_js" pages dev site --port "$port" --ip 127.0.0.1 \
    --inspector-port "$inspector") >"$tmp/serve.log" 2>&1 &
else
  (cd "$tmp" && WRANGLER_SEND_METRICS=false exec npx --yes wrangler pages dev site --port "$port" --ip 127.0.0.1 \
    --inspector-port "$inspector") >"$tmp/serve.log" 2>&1 &
fi
serve=$!
trap 'kill $serve 2>/dev/null || true; wait $serve 2>/dev/null || true; rm -rf "$tmp" 2>/dev/null || true; cs_cleanup' EXIT
cs_wait_url "http://127.0.0.1:$port/" 90 || { tail -40 "$tmp/serve.log" >&2; exit 1; }
run() { cs_side apps/desktop/tests/phone-stale-build.side "http://127.0.0.1:$port" --test "$1"; }
mv "$tmp"/site/assets/ProjectsPanel-*.js "$tmp/held/"
run "a chunk gone after a redeploy reloads the app"
mv "$tmp"/held/ProjectsPanel-*.js "$tmp/site/assets/"
run "projects opens and no page is cached as a chunk"
echo "phone stale build: all passed"
