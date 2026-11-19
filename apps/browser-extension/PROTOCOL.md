# Commonshell Browser Link: runner protocol, version 1

This is the contract between the Chrome extension in this folder and the
runner behind `cs test --target external`, which runs Selenium IDE `.side`
tests in the person's own Chrome. The runner is the server; the extension
connects out to it, and only after the person approves the run.

## 1. Starting a run

1. The runner listens on `ws://127.0.0.1:<port>/ext/<uuid>` (or
   `ws://[::1]:<port>/ext/<uuid>`). It binds loopback only, picks a random
   port, and makes a fresh v4 UUID and a fresh nonce for every run.
2. The runner opens this URL in the person's Chrome (for example with
   `open -a "Google Chrome" <url>` on macOS):

   ```
   chrome-extension://<extension id>/connect.html?relay=<ws url>&run=<test name>&nonce=<nonce>
   ```

   All three values are URL-encoded query parameters.
   - `relay`: the WebSocket URL from step 1.
   - `run`: the test's name as the person should see it, 1 to 200 characters.
   - `nonce`: 16 to 128 characters from `A-Z a-z 0-9 - _`. Use at least
     128 bits of randomness.

   `connect.html` is not a web-accessible resource, so web pages can't open
   or frame it. Only the runner (through the OS), or the person, can.
3. `connect.html` checks the parameters and **refuses** the request, without
   connecting anywhere, if:
   - `relay` isn't a `ws:` URL whose host is exactly `127.0.0.1` or `[::1]`
     (`localhost`, `0.0.0.0`, other addresses and names are all refused);
   - it has no port, or carries a user name, password, query or fragment;
   - its path isn't exactly `/ext/<uuid>`;
   - `nonce` or `run` is missing or malformed.
4. Otherwise it shows *Commonshell wants to run the test "<run>"*, a list of
   tabs it may use, and **Allow** and **Deny** buttons.
   - The list has "New tab" (a new `about:blank` tab) and every open tab whose
     URL is `http:`, `https:`, `file:` or exactly `about:blank`. `chrome://`,
     `edge://`, `devtools://`, `chrome-extension://` and other pages are never
     listed.
   - Allow stays disabled until a tab is picked, and for 400 ms after the page
     appears, so a stray click can't approve.
   - Nothing attaches until Allow is clicked. Every run asks again; there is
     no "remember" option in v1.
5. If another run is active, the page says *A Commonshell test is already
   running: "<run>" on <tab>* and offers **Stop that test**. Stopping it ends
   the first run (`detached`, reason `stopped_by_user`) and then shows the
   normal request for the new one.

## 2. Frames

Every frame is one WebSocket **text** frame holding one JSON object with a
`type`. Both sides ignore frames with a `type` they don't know, so new frame
types can be added later.

### Extension to runner

| Frame | When |
|---|---|
| `{"type":"hello","version":1,"nonce":"<nonce>","tab":<tabId>,"url":"<tab url>"}` | First frame after Allow. The debugger is already attached to the tab. |
| `{"type":"denied","version":1,"nonce":"<nonce>"}` | The only frame after Deny; the extension then closes the socket. Nothing was attached. |
| `{"type":"result","id":N,"ok":true,"value":<any>}` | Answer to call `N`. |
| `{"type":"result","id":N,"ok":false,"error":"<message>"}` | Call `N` failed or was refused. |
| `{"type":"cdp_event","method":"<CDP event>","params":{...}}` | A CDP event from the approved tab (only for domains the runner enabled). |
| `{"type":"detached","reason":"<reason>"}` | The run ended without the runner asking; the socket closes right after. |
| `{"type":"ping"}` | Keepalive, every 20 s and on a 30 s alarm. Ignore it (or answer `{"type":"pong"}`, which the extension ignores). |

`detached` reasons:

| Reason | Cause |
|---|---|
| `tab_closed` | The approved tab was closed. |
| `canceled_by_user` | The person clicked Cancel on Chrome's "started debugging this browser" bar. |
| `forbidden_url` | The tab went to a URL outside `http:`, `https:`, `file:`, `about:blank` (for example the person typed `chrome://settings`). |
| `stopped_by_user` | Stop in the toolbar popup, or "Stop that test" on another connect page. |
| `target_closed` | Chrome detached the debugger for another reason (for example the renderer crashed). |

Treat any other reason the same way: the run is over. The extension never
reattaches on its own; a new run needs a new connect page and a new Allow.

### Runner to extension

```
{"type":"call","id":N,"action":"<action>","args":{...}}
```

`id` must be a number; it is echoed in the `result`. Calls may overlap; each
gets exactly one `result`. Frames that aren't valid JSON, aren't `call`, or
have a non-numeric `id` are ignored.

## 3. Actions

| Action | Args | Value |
|---|---|---|
| `cdp` | `{"method":"Domain.method","params":{...}}` | The CDP result object. Runs `chrome.debugger.sendCommand` on the approved tab (top-level target only; no child sessions in v1). |
| `navigate` | `{"url":"..."}` | The `Page.navigate` result (`frameId`, `loaderId`). Fails if Chrome reports `errorText`. |
| `screenshot` | `{}` or `{"format":"png"\|"jpeg","quality":0-100}` | `{"format":"png","data":"<base64>"}` (via `Page.captureScreenshot`). |
| `info` | `{}` | `{"tab":<tabId>,"url":"...","title":"..."}` |
| `detach` | `{}` | `{"detached":true}`. Then the extension detaches the debugger, keeps the tab, and closes the socket (code 1000). No `detached` frame follows. |

Anything else answers `ok:false`, `error:"unknown action: <action>"`.

### URL rule

`navigate`, and `cdp` with `Page.navigate`, accept only `http:`, `https:`,
`file:` URLs and exactly `about:blank`. Anything else answers `ok:false`,
`error:"not allowed url: <url>"` and the tab doesn't move. (`file:` pages
also need "Allow access to file URLs" turned on for the extension in
chrome://extensions, or Chrome refuses them.)

### CDP allow-list

Allowed: every method in `Page`, `Runtime`, `DOM`, `Input`, `Emulation`,
`Log`, `Overlay` and `CSS`, plus exactly `Network.enable`, `Network.disable`
and `Accessibility.getFullAXTree`.

Everything else answers `ok:false`, `error:"not allowed: <method>"`. That
includes all of `Target.*`, `Browser.*`, `Storage.*`, `SystemInfo.*`,
`Fetch.*`, every other `Network.*` method (`getAllCookies`, `getCookies`,
`setCookie`, `setCookies`, `getResponseBody`, ...) and every other
`Accessibility.*` method. Method names must look like `Domain.method`.

## 4. While a run is active

- The approved tab is put in a purple tab group named "Commonshell test" (if
  it was in a group before, it goes back there afterwards). The toolbar icon
  shows a "TEST" badge. Chrome shows its own "started debugging this browser"
  bar.
- The connect tab closes itself and the approved tab is focused.
- Keepalive: the extension sends `{"type":"ping"}` every 20 s and runs a 30 s
  `chrome.alarms` alarm. Socket traffic is what keeps an MV3 service worker
  alive (Chrome 116+), so the worker isn't stopped mid-run.
- If the service worker is stopped anyway, its socket dies with it. When it
  starts again it detaches the debugger, ungroups the tab and clears the
  badge. It doesn't reconnect.
- If the runner closes the socket, the extension ends the run the same way.
- The toolbar popup shows the run name and tab, with a **Stop** button.

## 5. What the runner must check

The extension's checks protect the browser; the runner has to protect the
socket. Before trusting a connection the runner must:

1. Accept the WebSocket upgrade only on the exact path `/ext/<uuid>` it
   generated, and only while it is waiting for that run.
2. Check the `Origin` header is `chrome-extension://<extension id>`. The ID is
   fixed by the public `key` in `manifest.json`: `fgififcapjiaemdealhicdjabofplffh`
   for an unpacked install from any folder (a Web Store copy would get the
   store's ID; accept that one too once it exists). The matching private key
   is in the maintainer's Keychain, never in the repo; it is needed only to
   pack a .crx. Browsers
   set it and pages can't forge it; this keeps other web pages (which can
   reach loopback) and other extensions out.
3. Check the `Host` header is `127.0.0.1:<port>` or `[::1]:<port>` (stops DNS
   rebinding).
4. Require the first frame to be `hello` (or `denied`) with `version` 1 and
   the exact `nonce`. Close otherwise.
5. Accept one connection per run; close the listener after it.
6. Time out if no `hello` or `denied` arrives (the person may just close the
   page).

## 6. Permissions

| Permission | Why |
|---|---|
| `debugger` | `chrome.debugger.attach` / `sendCommand` / `onEvent` / `onDetach` on the one approved tab. This is the whole job. |
| `tabs` | Read tab URLs and titles for the list on connect.html, the URL in `hello` and `info`, and to see the tab close or change URL (`tabs.onRemoved`, `tabs.onUpdated`). Also to open "New tab" and close the connect tab. |
| `tabGroups` | Name and colour the "Commonshell test" group so the person can see which tab is under test. |
| `storage` | `chrome.storage.session` remembers the active run, so a restarted service worker can clean up (detach, ungroup, clear the badge) instead of leaving a tab marked. Session storage only; nothing is written to disk. |
| `alarms` | The 30 s keepalive alarm during a run. |

Not requested: `<all_urls>` or any host permission (the debugger permission
alone attaches to tabs and screenshots go through CDP), `scripting` (no
content scripts), `offscreen` (nothing runs off-screen), and no wasm CSP
(there's no wasm).

## 7. Known limits in v1

- One tab per run. Pop-ups and new tabs the page opens aren't attached.
- Cross-origin iframes that run out of process need `Target.*` child sessions,
  which are refused. Same-process frames work through `Page`/`DOM`/`Runtime`.
- `DOM.setFileInputFiles` is allowed (Selenium's file uploads need it), so an
  approved run can put any local file the runner names into a file input on
  the approved page.
- The run name shown to the person comes from the runner. Any local program
  can open connect.html with a name of its choosing; the person's approval is
  the gate.
