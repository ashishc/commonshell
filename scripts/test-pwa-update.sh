#!/bin/sh
# The phone app reloads itself into a newer deploy (src/pwa/update.ts): builds
# it, serves dist-pwa on 127.0.0.1:1441, and runs tests/commonshell/pwa-update.side.
# A helper on 127.0.0.1:8798 stands in for a deploy by rewriting version.json.
# The build is redone at the end, so dist-pwa is left as built.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
CS="${CS:-$root/target/debug/cs}"
export PATH="$HOME/.cargo/bin:$PATH"
(cd apps/desktop && npm run pwa:build >/dev/null)
(cd apps/desktop/dist-pwa && exec python3 -m http.server 1441 --bind 127.0.0.1) > target/pwa-http.log 2>&1 &
web=$!
python3 -c "
import http.server, json, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        json.dump({'build': '2099-01-01T00:00:00.000Z'}, open(sys.argv[1], 'w'))
        self.send_response(204); self.send_header('Access-Control-Allow-Origin', '*'); self.end_headers()
    def log_message(self, *a): pass
http.server.HTTPServer(('127.0.0.1', 8798), H).serve_forever()" "$root/apps/desktop/dist-pwa/version.json" &
deploy=$!
trap 'kill $web $deploy 2>/dev/null; (cd apps/desktop && npm run pwa:build >/dev/null)' EXIT
sleep 1
"$CS" test --side tests/commonshell/pwa-update.side --no-visual --no-reflect
