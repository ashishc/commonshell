#!/bin/sh
# The phone app reloads itself into a newer deploy (src/pwa/update.ts; cases in
# apps/desktop/tests/manual/pwa-update.md): serves a copy of the built dist-pwa on
# 127.0.0.1 and runs tests/commonshell/pwa-update.side. A helper stands in for a
# deploy by rewriting the copy's version.json; dist-pwa itself is never changed.
# PORT: default a free one. CS_PREBUILT=1 skips the build. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
[ -n "${CS_PREBUILT:-}" ] || (cd apps/desktop && npm run pwa:build >/dev/null)
port="$(cs_port PORT)"
tmp="$(cs_tmp pwa-update)"
cp -R apps/desktop/dist-pwa "$tmp/site"
# The helper is on the page's own site: the page's policy refuses plain http elsewhere.
python3 -I -c '
import functools, http.server, json, sys
class H(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/test-new-deploy": return super().do_GET()
        with open(sys.argv[1] + "/version.json", "w") as fh:
            json.dump({"build": "2099-01-01T00:00:00.000Z"}, fh)
        self.send_response(204); self.end_headers()
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2])), functools.partial(H, directory=sys.argv[1])).serve_forever()' "$tmp/site" "$port" &
web=$!
trap 'kill $web 2>/dev/null || true; wait $web 2>/dev/null || true; rm -rf "$tmp" 2>/dev/null || true; cs_cleanup' EXIT
cs_wait_url "http://127.0.0.1:$port/version.json" 10
cs_side tests/commonshell/pwa-update.side "http://127.0.0.1:$port"
echo "phone app update: all passed"
