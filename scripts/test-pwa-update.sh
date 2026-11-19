#!/bin/sh
# The phone app reloads itself into a newer deploy (src/pwa/update.ts; cases in
# apps/desktop/tests/manual/pwa-update.md): serves a copy of the built dist-pwa on
# 127.0.0.1 and runs tests/commonshell/pwa-update.side. A helper stands in for a
# deploy by rewriting the copy's version.json; dist-pwa itself is never changed.
# PORT, DEPLOY_PORT: default free ones. CS_PREBUILT=1 skips the build. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
[ -n "${CS_PREBUILT:-}" ] || (cd apps/desktop && npm run pwa:build >/dev/null)
port="$(cs_port PORT)" deploy_port="$(cs_port DEPLOY_PORT)"
tmp="$(cs_tmp pwa-update)"
cp -R apps/desktop/dist-pwa "$tmp/site"
python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$tmp/site" > "$tmp/web.log" 2>&1 &
web=$!
python3 -I -c '
import http.server, json, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        json.dump({"build": "2099-01-01T00:00:00.000Z"}, open(sys.argv[1], "w"))
        self.send_response(204); self.send_header("Access-Control-Allow-Origin", "*"); self.end_headers()
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[2])), H).serve_forever()' "$tmp/site/version.json" "$deploy_port" &
deploy=$!
trap 'kill $web $deploy 2>/dev/null || true; wait 2>/dev/null; rm -rf "$tmp"; cs_cleanup' EXIT
cs_wait_url "http://127.0.0.1:$port/version.json" 10
sed "s#127.0.0.1:8798#127.0.0.1:$deploy_port#g" tests/commonshell/pwa-update.side > "$tmp/pwa-update.side"
cs_side "$tmp/pwa-update.side" "http://127.0.0.1:$port"
echo "phone app update: all passed"
