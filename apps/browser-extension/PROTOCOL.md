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
| `whoami` | `{"machine","here","ips"}` | `{"machine","here":true\|false}`. `machine` is the agent's computer name (1-80 characters); `ips` its network addresses (up to 8, as it reports them: the link itself only knows the agent's key), shown in the popup next to the agent; `here` is `http://127.0.0.1:<port>/<secret>` on the agent's computer, answering `<secret>`. The extension fetches it: if it answers, the popup shows the agent as on "This computer", else "Remote machine". Optional; older extensions answer `unknown request`. An agent removed in the popup is refused (its key, and the client name and machine it gives) until New. |
| `test_start` | `{"run","nonce","from"?,"tab"?,"url_contains"?}` | At once (no Allow page): `{"type":"hello","version":1,"nonce","tab","url","full_access","domains"}`. `tab`: `"new"` (default: a new tab; a tab a failed session left is used again) or `"active"` (the active tab of the normal Chrome window used last, whether or not Chrome is in front). `url_contains`: the open tab whose URL contains it (the active one first, then the one used last), in any window. Extensions before 0.6 asked the person and could answer `{"type":"denied",...}`. |
| `test_call` | `{"nonce","action","args"}` | One call in the run's tab, below. Once the run is over: error `detached: <reason>`. |

Anything else: `unknown action: <action>`.

`test_call` actions:

| Action | Args | Value |
|---|---|---|
| `cdp` | `{"method","params"}` | `chrome.debugger.sendCommand` on the run's tab (any command). |
| `navigate` | `{"url"}` | `Page.navigate`'s result; fails on `errorText`. |
| `wait_load` | `{"before"?,"ms"?}` | Waits on Chrome's tab events until the tab has finished loading a page whose URL isn't `before` (any page with `before` null), or `ms` passed (default 60000, at most 180000): `{"url","title","status","timedOut","reattached"}`, where the tab really is. |
| `screenshot` | `{}` | `{"format":"png","data":"<base64>"}` |
| `info` | `{}` | `{"tab","url","title","status","reattached"}` (`reattached`: how often a page load cost the debugger and it was attached again) |
| `state` | `{}` | `{"dialog":null\|{"type","message","default"?},"tabs":[{"tab","url","title","current"}]}`: the open dialog, and the session's tabs (its own and those its pages opened). |
| `use_tab` | `{"tab"}` | Moves the session to one of those tabs. When a tab a page opened closes, the session goes back to the one before. |
| `logs` | `{}` | `{"logs":[{"level","text","where"?,"at"}]}`: console messages and uncaught exceptions, the last 300. |
| `requests` | `{}` | `{"requests":[{"method","url","type","status","ms"?,"error"?}]}`, the last 300. |
| `detach` | `{}` | `{"detached":true}`; the debugger detaches and the tab stays. |
| `progress` | a runner event: `{"type":"run_start","name","steps":[{"index","command","target","value"}]}`, `{"type":"step","index","state":"running"\|"ok"\|"fail","error"?,"ms"?}`, `{"type":"run_end","passed"}` | `{}`. The popup lists the .side's steps and marks each (`cs test --target remote` sends these; no CDP). |
| `recording` | `{}` | `{"recording","url","steps":[{"command","target","value"}]}`: what the person did after clicking Record in the popup, as Selenium IDE commands (passwords become `${PASSWORD}`). |

The session belongs to the tab, not to Chrome's debugger target: when loading
a page swaps the tab's process (a cross-site navigation, a sign-in redirect)
and Chrome detaches the debugger, the extension attaches to the same tab again
(for up to 15 s) and the session carries on; a command cut off by it waits for
that and runs again (a navigation counts as done).

`state`'s dialog, `logs`, `requests` and opened tabs need `"watch": true` in
`test_start` (the MCP server sends it). With it, a command that a dialog holds
up fails at once with `dialog: {"type","message"}`; answer it with `cdp`
`Page.handleJavaScriptDialog`. They are kept in memory for the session only.

`detached` reasons: `tab_closed`, `canceled_by_user` (Cancel on Chrome's
debugging bar), `target_closed` (attaching again failed: the reason says which
action detached it, and where the tab was), `stopped_by_user` (Stop in
the popup), `link_lost` (the link dropped mid-run), `closed`/`not_running`.

## MCP tools (`apps/browser-mcp`)

The agent's MCP server dials the code and holds one session: `browser_start`
is `test_start` (after `whoami` on connect; the popup names the agent, from
its MCP client name, and where it runs); `browser_navigate`, `browser_snapshot` (numbered visible
elements, tagged `data-cs-ref`), `browser_click`, `browser_type`,
`browser_press_key`, `browser_evaluate` are `cdp` calls (Runtime, Input);
`browser_screenshot` is `screenshot`; `browser_record_start/stop` takes JPEG
`Page.captureScreenshot` frames and writes a Motion JPEG movie on the agent's
computer (MP4 with ffmpeg or macOS avconvert); `browser_stop` is `detach`.
The extension adds nothing for these, so the same rules apply.

## What protects the person

- **The code is the key.** There is no Allow click: whoever has the code
  (address + secret token) can start a run. The popup lists every connected
  agent as on "This computer" (it answered the 127.0.0.1 check) or "Remote
  machine", with the computer name it gives. New code cuts every agent off.
  One run at a time; the tab shows Chrome's debugging bar and the icon pulses
  with a USE badge ("In use by …" on hover); Stop is in the popup.
- **One tab only.** Calls go to the run's tab, only for that run's nonce and
  only from the connection that asked.
- **Full access in that tab.** Any DevTools command and any page, including
  its cookies, storage and network; nothing in other tabs. `hello` carries
  `full_access: true` and `domains: []` for older agents.
- **No reattach.** A worker restarted mid-run detaches the tab and never
  reattaches; the agent starts a new run.

## Permissions

| Permission | Why |
|---|---|
| `debugger` | Attach to the run's one tab and send it CDP. |
| `tabs` | Open a new tab or find the active / `url_contains` tab for a run, open the step editor, and track tab loads, replacements, or closes. |
| `storage` | The device key, connection token, removed-client list, on/off switch, connection mode and relay URL, UI preferences (`showRuns`, opt-in `shareUsage`), recent `.side` commands tried by agents, and local usage counts (plus a random ID only while `shareUsage` is turned on) in `local`; the active tab ID in `session` to clean up after a restart. |
| `alarms` | Restart listening every 30 s if it stopped. |

No host permissions, no content scripts. The CSP adds only
`'wasm-unsafe-eval'` for the bundled wasm; no remote code is loaded.

## Known limits

- One tab per run; pop-ups and cross-origin out-of-process iframes aren't attached.
- Every call goes through a relay, so a test runs slower than in a local browser.
- `DOM.setFileInputFiles` is allowed (file uploads), so an approved run can put
  files the runner names into a file input on the approved page.
