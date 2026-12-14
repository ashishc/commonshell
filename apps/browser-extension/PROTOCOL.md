# Commonshell Browser Link

A Chrome extension that lets AI agents and Commonshell use one tab of this
browser, from this computer or any other, like the Playwright MCP extension
but over the internet. Clients: the MCP server `apps/browser-mcp` (any agent)
and `cs test --target remote --browser <code>` (crates/cs-core/src/webtest/remote.rs).

## The link: end-to-end encrypted, peer to peer

- **Connection code.** The popup shows `csb1.` + base64url JSON
  `{addr, token, name}`: this browser's address and a random 24-byte token.
  Whoever has the code can connect and *ask* for a session; New code makes a
  new token, and old codes stop connecting (agents connected with them are
  dropped).
- **Transport.** `crates/cs-web` built to WebAssembly (`scripts/build-extension.sh`
  puts it in `pkg/`): an iroh endpoint, QUIC with TLS 1.3, ALPN
  `commonshell/browser/1`. The browser's Ed25519 key is its address, so a
  client that dials the code's address talks only to this browser. A browser
  can't send UDP, so packets go through iroh relays, which forward ciphertext
  only. Nothing listens on a local port.
- **Hello.** A client's first request is `hello {"token"}`; a wrong token is
  answered `wrong connection code` and the connection closed. The token is
  compared in constant time.
- **Keys.** This browser's key and the token are in `chrome.storage.local`
  (only this extension can read them).
- **Staying online.** An extension API call every 20 s keeps the worker (and
  the link) running; a 30 s alarm restarts listening if it stopped.

## Requests

Frames are 4-byte big-endian length + JSON: the client sends
`{"id","name","args"}`, the extension answers `{"id","ok","value"|"error"}`.

| Action | Args | Answer |
|---|---|---|
| `hello` | `{"token"}` | `{"name","version":1}` |
| `test_start` | `{"run","nonce","from"?}` | After the person decides: `{"type":"hello","version":1,"nonce","tab","url"}`, or `{"type":"denied","version":1,"nonce","why":"denied"\|"page_closed"}`. |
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
| `progress` | a runner event: `{"type":"run_start","name","steps":[{"index","command","target","value"}]}`, `{"type":"step","index","state":"running"\|"ok"\|"fail","error"?,"ms"?}`, `{"type":"run_end","passed"}` | `{}`. The popup lists the .side's steps and marks each (`cs test --target remote` sends these; no CDP). |
| `recording` | `{}` | `{"recording","url","steps":[{"command","target","value"}]}`: what the person did after clicking Record in the popup, as Selenium IDE commands (passwords become `${PASSWORD}`). |

`detached` reasons: `tab_closed`, `canceled_by_user` (Cancel on Chrome's
debugging bar), `target_closed`, `forbidden_url`, `stopped_by_user` (Stop in
the popup), `link_lost` (the link dropped mid-run), `closed`/`not_running`.

## MCP tools (`apps/browser-mcp`)

The agent's MCP server dials the code and holds one session: `browser_start`
is `test_start` (the Allow page names the agent, from its MCP client name,
and the session); `browser_navigate`, `browser_snapshot` (numbered visible
elements, tagged `data-cs-ref`), `browser_click`, `browser_type`,
`browser_press_key`, `browser_evaluate` are `cdp` calls (Runtime, Input);
`browser_screenshot` is `screenshot`; `browser_record_start/stop` takes JPEG
`Page.captureScreenshot` frames and writes a Motion JPEG movie on the agent's
computer (MP4 with ffmpeg or macOS avconvert); `browser_stop` is `detach`.
The extension adds nothing for these, so the same rules apply.

## What protects the person

- **Every run needs Allow.** `test_start` opens `connect.html?nonce=…`, which
  names who asks (as it says) and the session. The person picks one tab ("New tab" or an open
  `http`/`https`/`file`/`about:blank` tab); Allow is disabled for 400 ms so a
  stray click can't approve. Deny or closing the page answers `denied`. The
  page refuses any nonce a connected agent isn't waiting for, so pages can't forge
  a request. One run at a time; the tab shows Chrome's debugging bar and the
  icon a TEST badge; Stop is in the popup.
- **One tab only.** Calls go to the approved tab, only for that run's nonce and
  only from the connection that asked.
- **URLs.** `navigate` and `Page.navigate` accept only `http:`, `https:`,
  `file:` and exactly `about:blank`; if the tab goes anywhere else the run ends
  (`forbidden_url`).
- **Allowed sites (popup).** A list like `example.com, mysite.dev` (each with
  its subdomains) limits the tab to `http(s)` pages on those sites, plus
  `about:blank`, with or without Full access. Saving a narrower list ends a
  run whose tab is now outside it. Empty: any site.
- **Full access (popup, off by default, "at your own risk").** Lifts the CDP
  allow-list and the URL rule above (not the sites list): any command in the
  approved tab, including cookies, storage and network. Every run still
  needs Allow, and the Allow page says it's on. `hello` carries
  `full_access` and `domains` so the agent knows.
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
| `storage` | The device key, the connection token, the access settings, the usage counts and their random install ID (local); the active tab, to clean up after a restart (session). |
| `alarms` | Restart listening every 30 s if it stopped. |
| `nativeMessaging` | Optional "Over SSH" mode: talk to the local Commonshell helper (`com.commonshell.browser_link`, installed by `cs browser-link install`) to start and stop the local relay and `ssh -R` tunnel. |

No host permissions, no content scripts. The CSP adds only
`'wasm-unsafe-eval'` for the bundled wasm; no remote code is loaded.

## Known limits

- One tab per run; pop-ups and cross-origin out-of-process iframes aren't attached.
- Every call goes through a relay, so a test runs slower than in a local browser.
- `DOM.setFileInputFiles` is allowed (file uploads), so an approved run can put
  files the runner names into a file input on the approved page.
