# Manual tests: `cs test --target external`

These check the runner side (the Rust relay in `crates/cs-core/src/webtest/external.rs`
and the CDP session in `cdp.rs`) against the extension. Run them by hand before
trusting `cs-test-e2e.mjs`, which automates them. Each case is one thing to check.

Never use your real Chrome profile, the running Commonshell app or its shared
browser. Set up a throwaway everything:

```
export COMMONSHELL_HOME=$(mktemp -d /tmp/cs-ext-home.XXXXXX)
mkdir -p /tmp/cs-ext-manual
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  --user-data-dir=/tmp/cs-ext-manual --no-first-run
```

In that Chrome window: chrome://extensions, turn on Developer mode, "Load unpacked",
pick `apps/browser-extension`. The id shown must be `fgififcapjiaemdealhicdjabofplffh`.

`cs test` opens the connect page with `open -a "Google Chrome"`, which goes to whichever
Chrome is running. With only the throwaway Chrome open that is the one; to be sure,
point the opener at a script that just prints the URL, and paste it into the
throwaway window yourself:

```
printf '#!/bin/sh\necho "$1" > /tmp/cs-ext-url\n' > /tmp/cs-ext-opener && chmod +x /tmp/cs-ext-opener
export COMMONSHELL_EXTERNAL_OPENER=/tmp/cs-ext-opener
```

Serve the fixture: `python3 -m http.server 8765 --bind 127.0.0.1 -d apps/browser-extension/tests/fixtures`
and use `apps/browser-extension/tests/fixtures/external.side` (its URL is
`http://127.0.0.1:8765/form.html`).

## R1. A run that passes
1. `cs test --side apps/browser-extension/tests/fixtures/external.side --target external --no-visual --no-reflect`
2. Expect: it prints that it is waiting for Chrome. Open the URL from /tmp/cs-ext-url.
3. Expect: "Commonshell wants to run the test "External form"". Pick "New tab", click Allow.
4. Expect: the connect tab closes, the new tab joins the purple "Commonshell test" group,
   Chrome shows its debugging bar, and the steps run in it: the form fills in, the
   checkbox ticks, the select changes, the heading reads "Saved bob".
5. Expect: `cs test` prints PASS with every step ok; the tab stays open, leaves the group
   and the debugging bar goes away.

## R2. Deny
1. Run the R1 command again; open the URL; click Deny.
2. Expect: `cs test` fails at once with "you denied the test run in Chrome"; no tab
   group, no debugging bar.

## R3. Nobody answers (timeout)
1. `COMMONSHELL_EXTERNAL_TIMEOUT_SECS=5 cs test --side … --target external --no-visual --no-reflect`
   and don't open the URL.
2. Expect: after 5 s it fails with "Chrome didn't connect within 5 s" and the steps to
   install or enable the extension (chrome://extensions, Developer mode, Load unpacked,
   apps/browser-extension).

## R4. The tab closes mid-run
1. Run `apps/browser-extension/tests/fixtures/external-slow.side` (it pauses 8 s after
   opening the page) the same way; Allow on "New tab".
2. While it pauses, close the test tab.
3. Expect: the run stops at once with "Chrome ended the test run: tab closed" and the
   note that Commonshell doesn't reconnect; no further steps run; exit status 1.

## R5. Stop from the popup / Cancel on the debugging bar
1. Run external-slow.side again; Allow.
2. During the pause, click Stop in the extension's toolbar popup.
3. Expect: "Chrome ended the test run: stopped by user".
4. Repeat, clicking Cancel on Chrome's "started debugging this browser" bar instead.
   Expect: "canceled by user".

## R6. Wrong Origin, Host or path is refused
1. Start a run (R1 step 1) and copy the relay from the URL (`ws://127.0.0.1:<port>/ext/<uuid>`).
2. From a terminal: `curl -i -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' -H 'Origin: https://evil.test' http://127.0.0.1:<port>/ext/<uuid>`
3. Expect: HTTP 403, and `cs test` keeps waiting. Repeat with the right Origin
   (`chrome-extension://fgififcapjiaemdealhicdjabofplffh`) but path `/ext/other`
   (expect 404) and with `-H 'Host: localhost:<port>'` (expect 403).
4. Then open the real connect URL and Allow: the run still works.

## R7. Unsupported command
1. Run a .side with a `swipeUp` step on `--target external`.
2. Expect: that step fails with "… isn't supported on --target external" (the run
   stops there like any failed assert).

## R8. Only loopback
1. While `cs test --target external` waits, `lsof -nP -iTCP -sTCP:LISTEN | grep cs`.
2. Expect: one listener on `127.0.0.1:<port>`, never `*:` or `0.0.0.0`. After Allow
   the listener is gone (only the established connection remains).
