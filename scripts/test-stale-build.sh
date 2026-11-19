#!/bin/sh
# The phone app after a redeploy (apps/desktop/tests/phone-stale-build.side):
# the built app served like Cloudflare Pages; a screen's chunk is removed (as
# a new deploy renames it), then put back. On port 4891 (the .side file's url).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root/apps/desktop"
CS="${CS:-$root/target/debug/cs}"
PORT=4891
npm run pwa:build >/dev/null
held="$(mktemp -d)"
npx wrangler pages dev dist-pwa --port "$PORT" --ip 127.0.0.1 >"$held/serve.log" 2>&1 &
serve=$!
trap 'mv "$held"/*.js dist-pwa/assets/ 2>/dev/null; kill $serve 2>/dev/null; rm -rf "$held"' EXIT
for _ in $(seq 1 60); do curl -sf -o /dev/null "http://127.0.0.1:$PORT/" && break; sleep 0.5; done
side=tests/phone-stale-build.side
mv dist-pwa/assets/ProjectsPanel-*.js "$held/"
"$CS" test --side $side --test "a chunk gone after a redeploy reloads the app" --shared-browser --no-visual --no-reflect
mv "$held"/ProjectsPanel-*.js dist-pwa/assets/
"$CS" test --side $side --test "projects opens and no page is cached as a chunk" --shared-browser --no-visual --no-reflect
echo "phone stale build: all passed"
