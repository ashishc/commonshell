# Manual tests: Commonshell Browser Link

Run these by hand before trusting `run.sh`. Each case is one thing to check.
Use a throwaway Chrome profile, never your real one:

```
mkdir -p /tmp/cs-ext-manual
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  --user-data-dir=/tmp/cs-ext-manual --no-first-run
```

Branded Chrome 137+ ignores `--load-extension`, so load the extension in that
profile with chrome://extensions, Developer mode, "Load unpacked", and pick
`apps/browser-extension`. Note the extension id it shows.

Start the test relay. It listens on 127.0.0.1 only, serves the fixture page
and prints the connect URL:

```
node apps/browser-extension/tests/relay.mjs --ext-id <id> [--run "Manual run"]
```

Paste the printed connect URL into the address bar of the test profile.

## M1. Allow, then calls work
1. Open the fixture URL the relay prints in a tab.
2. Open the connect URL. Expect: "Commonshell wants to run the test "Manual run"",
   a list with "New tab" and the fixture tab, and no chrome:// tabs in it.
3. Allow is disabled until a tab is picked. Pick the fixture tab; click Allow.
4. Expect: the connect tab closes; the fixture tab is focused, inside a purple
   tab group named "Commonshell test"; the toolbar icon has a "TEST" badge;
   Chrome shows its "is debugging this browser" bar.
5. The relay prints `hello` with version 1, the nonce it generated, the tab id
   and the fixture URL; then `Runtime.evaluate document.title` = "CS fixture";
   then the click on the button; then the heading reads "Clicked 1".
6. The fixture page shows "Clicked 1".
7. Open the toolbar popup. Expect: run name, tab title and URL, and Stop.

## M2. Stop from the popup
1. During M1's run (relay started with `--hold`), click Stop in the popup.
2. Expect: the relay prints `detached stopped_by_user` and the socket closes;
   the tab stays open, leaves the group, the badge and the debugging bar go.

## M3. Deny
1. Open a fresh connect URL. Click Deny.
2. Expect: the page says "Denied"; the relay prints `denied` with the nonce and
   the socket closes; no debugging bar appears; no tab group appears.

## M4. Non-loopback relay is refused
1. Open `connect.html?relay=ws://192.168.1.5:9000/ext/<uuid>&run=x&nonce=<16+ chars>`.
2. Expect: "Refused: the relay must be on this computer…", no Allow button.
3. Repeat with `ws://localhost:<port>/ext/<uuid>`, `ws://127.0.0.1:<port>/other`
   and `wss://127.0.0.1:<port>/ext/<uuid>`. All refused; the relay never
   sees a connection.

## M5. Forbidden CDP method is refused
1. During a run, the relay sends `cdp Storage.clearDataForOrigin`.
2. Expect: `ok:false`, `error:"not allowed: Storage.clearDataForOrigin"`.
   Same for `Target.getTargets`, `Browser.getVersion`, `Network.getAllCookies`.

## M6. Closing the tab
1. During a run (`--hold`), close the approved tab.
2. Expect: relay prints `detached tab_closed`, then the socket closes.

## M7. Forbidden URL
1. During a run, the relay sends `cdp Page.navigate {url:"chrome://settings"}`
   and `navigate {url:"chrome://settings"}`.
2. Expect: both `ok:false` with `not allowed url`; the tab stays where it was.
3. Type `chrome://settings` into the approved tab's address bar.
4. Expect: relay prints `detached forbidden_url` and the socket closes.

## M8. Cancel from Chrome's debugging bar
1. During a run, click Cancel on "Commonshell Browser Link started debugging this browser".
2. Expect: relay prints `detached canceled_by_user`; nothing reattaches.

## M9. One run at a time
1. During a run, open a second connect URL.
2. Expect: "A Commonshell test is already running: …" and "Stop that test".
3. Click it. Expect: the first relay gets `detached stopped_by_user`; the page
   now shows the normal approval request for the second run.

## Automation status

`tests/run.sh` automates M1 (`allow`), M2 (`popup_stop`), M3 (`deny`),
M4 (`non_loopback`), M5 (`forbidden_cdp`), M6 (`tab_closed`),
M7 (`forbidden_url`) and M9 (`one_at_a_time`, which also checks that the
runner closing its socket ends the run). M8 stays manual: WebDriver can't
click Chrome's debugging bar.
