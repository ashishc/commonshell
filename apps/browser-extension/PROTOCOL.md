# Commonshell Browser Link

A Chrome extension that lets a paired Commonshell Mac run web tests in one tab
of this browser, on this computer or any other, like the Playwright MCP
extension, but over the internet. Runner: `cs test --target remote` (crates/cs-core/src/webtest/remote.rs).

## The link: end-to-end encrypted, peer to peer

- **Pairing.** The person pastes the code from Commonshell → Settings → Phone
  into the toolbar popup (single use, short-lived). The extension pairs as a
  session-only device, like the phone web app.
- **Transport.** `crates/cs-web` built to WebAssembly (`scripts/build-extension.sh`
  puts it in `pkg/`): an iroh endpoint, QUIC with TLS 1.3. Both ends prove
  their Ed25519 device keys, so only the paired Mac and this browser can read
  the traffic. A browser can't send UDP, so packets go through iroh relays,
  which forward ciphertext only. Nothing listens on a port, on either side.
- **Keys.** This browser's key and the paired Macs are in `chrome.storage.local`
  (only this extension can read it). Remove in the popup forgets a Mac.
- **Staying online.** The worker connects to each paired Mac, sends
  `remote_browser_attach {"name","agent","features":["tests"]}`, pings every
  20 s (`remote_browser_ping`, which also keeps the worker alive) and a 30 s
  alarm reconnects.

## Actions

The Mac sends `browser_call {"call","action","args"}` events; the extension
answers each with `remote_browser_result {"call","ok","value"|"error"}`.

| Action | Args | Answer |
|---|---|---|
| `test_start` | `{"run","nonce"}` | After the person decides: `{"type":"hello","version":1,"nonce","tab","url"}`, or `{"type":"denied","version":1,"nonce","why":"denied"\|"page_closed"}`. |
| `test_call` | `{"nonce","action","args"}` | One call in the approved tab, below. Once the run is over: error `detached: <reason>`. |

Anything else: `unknown action: <action>`.

`test_call` actions:

| Action | Args | Value |
|---|---|---|
| `cdp` | `{"method","params"}` | `chrome.debugger.sendCommand` on the approved tab (allow-list below). |
| `navigate` | `{"url"}` | `Page.navigate`'s result; fails on `errorText`. |
| `screenshot` | `{}` | `{"format":"png","data":"<base64>"}` |
| `info` | `{}` | `{"tab","url","title"}` |
| `detach` | `{}` | `{"detached":true}`; the debugger detaches and the tab stays. |

`detached` reasons: `tab_closed`, `canceled_by_user` (Cancel on Chrome's
debugging bar), `target_closed`, `forbidden_url`, `stopped_by_user` (Stop in
the popup), `link_lost` (the link dropped mid-run), `closed`/`not_running`.

## Screenshots and video (`cs mcp`)

The MCP tool `remote_browser` holds a run open between calls: `start {name}`
(the same `test_start` and Allow page), then `screenshot` (the `screenshot`
call, saved as a PNG under the captures folder and returned as an image),
`record_start {fps}` / `record_stop`, `navigate {url}`, `info`, and `stop`
(`detach`). A recording is JPEG `Page.captureScreenshot` calls taken from the
Mac and written there as a movie (MP4 on macOS). The extension adds nothing
for it, so the same rules apply. The frame rate depends on the link: about
2 to 3 frames a second through a relay.

## What protects the person

- **Every run needs Allow.** `test_start` opens `connect.html?nonce=…`, which
  names the Mac and the test. The person picks one tab ("New tab" or an open
  `http`/`https`/`file`/`about:blank` tab); Allow is disabled for 400 ms so a
  stray click can't approve. Deny or closing the page answers `denied`. The
  page refuses any nonce a paired Mac isn't waiting for, so pages can't forge
  a request. One run at a time; the tab shows Chrome's debugging bar and the
  icon a TEST badge; Stop is in the popup.
- **One tab only.** Calls go to the approved tab, only for that run's nonce and
  only from the Mac that asked.
- **URLs.** `navigate` and `Page.navigate` accept only `http:`, `https:`,
  `file:` and exactly `about:blank`; if the tab goes anywhere else the run ends
  (`forbidden_url`).
- **CDP allow-list.** All of `Page`, `Runtime`, `DOM`, `Input`, `Emulation`,
  `Log`, `Overlay`, `CSS`, plus exactly `Network.enable`, `Network.disable`,
  `Accessibility.getFullAXTree`. Everything else is refused, including
  `Target.*`, `Browser.*`, `Storage.*`, `Fetch.*` and the cookie and
  response-body `Network.*` methods.
- **No reattach.** A worker restarted mid-run detaches the tab and never
  reattaches; a new run needs a new Allow.

## Permissions

| Permission | Why |
|---|---|
| `debugger` | Attach to the one approved tab and send it CDP. |
| `tabs` | List tabs on the Allow page, open "New tab", see the tab close or change URL. |
| `storage` | The device key and paired Macs (local); the active tab, to clean up after a restart (session). |
| `alarms` | Reconnect to paired Macs every 30 s. |

No host permissions, no content scripts. The CSP adds only
`'wasm-unsafe-eval'` for the bundled wasm; no remote code is loaded.

## Known limits

- One tab per run; pop-ups and cross-origin out-of-process iframes aren't attached.
- Every call goes through a relay, so a test runs slower than in a local browser.
- `DOM.setFileInputFiles` is allowed (file uploads), so an approved run can put
  files the runner names into a file input on the approved page.
