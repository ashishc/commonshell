#!/bin/sh
# End-to-end test of the Browser button's in-use light (apps/desktop/tests/browser-led.side,
# cases in apps/desktop/tests/manual/browser-led.md), with the real UI served by the test
# bridge. The bridge has a data folder of its own, so it takes its own live socket and
# shared browser, never the running app's; run events go to that socket the way `cs test`
# sends them. `cs test` itself uses yet another folder, so its own runs don't light it.
# PORT: the bridge's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
cs_build_ui
port="$(cs_port PORT)"
state="$(cs_tmp state)" home="$(cs_tmp led)"
echo '{"settings": {"mode": "chat"}}' > "$state/sessions.json"
api() { curl -s -m 90 "http://127.0.0.1:$port/session" -d "$1" >/dev/null; }
bridge=""
stop() { [ -n "$bridge" ] && api '{"name":"browse","args":{"action":"close"}}' || true; kill $bridge 2>/dev/null || true; wait $bridge 2>/dev/null || true; rm -rf "$state" "$home" 2>/dev/null || true; cs_cleanup; }
trap stop EXIT
cs_bridge "$home" "$state" "$port"
live() {
  if cs_is_windows; then
    CS_LIVE_SOCK="$(cs_win_path "$home/live.sock")" CS_LIVE_MSG="$1" \
      pwsh -NoProfile -NonInteractive -Command '
        $ep = [System.Net.Sockets.UnixDomainSocketEndPoint]::new($env:CS_LIVE_SOCK)
        $s = [System.Net.Sockets.Socket]::new([System.Net.Sockets.AddressFamily]::Unix, [System.Net.Sockets.SocketType]::Stream, [System.Net.Sockets.ProtocolType]::Unspecified)
        $s.Connect($ep)
        [void]$s.Send([System.Text.Encoding]::UTF8.GetBytes($env:CS_LIVE_MSG + "`n"))
        $s.Close()
      '
  else
    python3 -I -c 'import socket,sys; s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())' \
      "$home/live.sock" "$1"
  fi
}
run() { cs_side apps/desktop/tests/browser-led.side "http://127.0.0.1:$port" --test "$1"; }
run "no light while nothing uses the microbrowser"
live '{"type":"run_start","run_id":"led1","name":"led","base_url":"http://example.test","steps":[{"index":0,"command":"pause","target":"9000","value":""}]}'
run "the light pulses while a test runs"
live '{"type":"run_end","run_id":"led1","passed":true,"final_url":"http://example.test"}'
run "the light goes off when the run ends"
api '{"name":"browse","args":{"action":"open","url":"about:blank"}}'
run "the light stays on while the shared browser is open"
api '{"name":"browse","args":{"action":"close"}}'
run "the light goes off once the shared browser closes"
echo "browser LED UI: all passed"
