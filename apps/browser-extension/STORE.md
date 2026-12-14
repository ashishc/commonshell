# Chrome Web Store listing

Package: `sh scripts/package-extension.sh` → `target/commonshell-browser-link-<version>.zip`
(the manifest without `key`; the Chrome Web Store assigns the extension ID). Bump
`version` in `manifest.json` for every upload after the first.

## Store listing

- **Title (Name):** Commonshell Browser Link
- **Short name:** Commonshell
- **Category:** Developer Tools
- **Language:** English
- **License / Pricing:** Free, open source (Apache 2.0). No ads, no affiliate links, no third-party tracking.
- **Summary (107 / 132 chars max; matches `manifest.json` `description`):**
  `Run web tests and let paired AI agents use one Chrome tab from anywhere, over an end-to-end encrypted link.`
- **Homepage URL:** `https://commonshell.com`
- **Support URL:** `https://github.com/ashishc/commonshell/issues`
- **Support email:** `ashish@commonshell.com`
- **Privacy policy URL:** `https://commonshell.com/browser-link/privacy/`
- **Detailed description:**

  Commonshell Browser Link lets you run Selenium `.side` web tests remotely and lets AI coding agents (Claude Code, Cursor, Codex, Kiro, Antigravity, or any MCP client) work in one Chrome tab you pair, from anywhere, over an end-to-end encrypted link.

  • Connection code is the key. Share the code only with agents you trust: paired clients get full control of one session tab (or your active tab / matching URL tab when requested), survive cross-site page loads and redirects cleanly, and cannot see your other tabs.
  • Clear visual control. Flip the top-right on/off switch to pause all connections and relay traffic, see every connected client ("This computer" vs "Remote machine" with reported IPs) and click Remove to lock out a client, click Stop in the popup to end a run, or click New on the Agent tab to revoke older connection codes. Chrome shows its debugging banner and the icon displays a `TEST` badge during a run.
  • One-file client download, zero npm install. Download `commonshell-browser.mjs` directly from the Agent tab (contains the JS client, MCP server, and bundled WebAssembly link) or use the open-source `commonshell-browser-mcp` server.
  • Live test runner, agent commands, and step editor. While Commonshell runs a `.side` test remotely, the popup lists each step with live pass/fail status, or runs in a background tab ("Headless run") while you keep working. See the `.side` commands an agent tried with pass/fail indicators and Copy as `.side`, or open the built-in step editor to inspect, reorder, edit, import, or download `.side` files.
  • Record steps when an agent gets stuck. Click Record in the popup, perform the steps yourself in the session tab, and the agent reads them (`browser_get_recording`) as Selenium IDE steps—or copy them as a `.side` test. Password fields are never recorded (replaced with `${PASSWORD}`).
  • End-to-end encrypted peer-to-peer link. Uses QUIC with TLS 1.3 (iroh) and a per-browser Ed25519 key. When a relay carries traffic through firewalls, it forwards encrypted packets only and cannot read them.
  • Two connection modes:
    1. This computer (default — uses `cs relay` on `127.0.0.1`, nothing leaves your computer)
    2. Over relay — choose either the public iroh relay (operated by n0, forwarding ciphertext only) or your own self-hosted relay URL (nothing is contacted until you pick one)

  Open source under Apache 2.0 (`https://github.com/ashishc/commonshell/tree/main/apps/browser-extension`). No ads, no affiliate code, and no analytics sent by default (optional anonymous session/test counts are off unless you opt in under About → Privacy).

  Agent-side MCP server: `commonshell-browser-mcp` (`apps/browser-mcp`) or the downloaded `commonshell-browser.mjs`.
  Research behind `.side` test execution: `https://commonshell.com/research/test-tokens/`

## Store graphic assets

- **Store icon:** `icons/icon-128.png` (128×128 PNG, already in package).
- **Screenshots (required: at least 1, up to 5; 1280×800 PNG, 24-bit RGB no alpha — current v0.5.0 captures committed in `store-assets/`; refresh #1 and #2 for v0.6.0 before uploading):**
  1. Toolbar popup (`popup.html`, Connect tab) showing Ready state, on/off switch, connection mode selector, connected clients with Remove, and connection code. *(Replaces v0.5.0 `store-assets/01-approval-page.png` since `connect.html` was removed in 0.6.0.)*
  2. Toolbar popup (`popup.html`, Agent tab) showing the one-file `commonshell-browser.mjs` download, prompt, and code controls. *(Updates v0.5.0 `store-assets/02-popup-ready.png`.)*
  3. `store-assets/03-active-test-run.png` — Active test tab showing Chrome's debugging banner, `TEST` badge, and live `.side` step pass/fail list / agent's commands in the popup.
  4. `store-assets/04-step-editor.png` — Built-in `.side` step editor (`editor.html`) with pass/fail indicators and edit/download controls.
- **Small promo tile (440×280 PNG/JPEG, no alpha):** optional.
- **Marquee promo tile (1400×560 PNG/JPEG, no alpha):** optional.

## Privacy practices tab (Chrome Web Store review form)

- **Single purpose description:**
  Let the user run remote Selenium `.side` web tests and allow AI agents they pair (using the extension's connection code) to automate one Chrome tab over an end-to-end encrypted peer-to-peer link.

- **Permission justifications:**
  - `debugger`: Required to automate and inspect the single tab used by a paired test or agent session via the Chrome DevTools Protocol (navigation, clicks, typing, DOM snapshot, screenshots, and recording user steps). It attaches only when a client holding the user's connection code starts a session, stays attached to that single tab across cross-site process swaps, and detaches immediately when the run ends, the user clicks Stop/Cancel, flips the extension off, removes the client, or closes the tab.
  - `tabs`: Used to open a new session tab or select the requested active / matching-URL tab, open the built-in `.side` step editor (`editor.html`), read the session tab's URL/title/load status (`info`, `wait_load`), and follow tab replacements or clean up if the tab closes.
  - `storage`: Stores this browser's generated Ed25519 device key, connection code secret token, removed-client list, on/off switch state, connection mode and relay URL, UI preferences (`showRuns`, opt-in `shareUsage`), recent `.side` commands tried by agents, local session/test counts, and step editor drafts in `chrome.storage.local`, plus the active tab ID in `chrome.storage.session` so the debugger detaches cleanly after a service worker restart.
  - `alarms`: Runs a periodic 30-second alarm (`commonshell-link`) to restart the peer-to-peer listener if the Manifest V3 service worker stopped while idle (when the extension switch is on), so the user's paired agent or test runner can reach the browser when needed.

- **Host permissions:** None. No `<all_urls>`, no `http://*/*`, no `https://*/*`, no `scripting` permission, no `nativeMessaging`, and no content scripts.

- **Are you using remote code?** **No.**
  - *Justification if asked:* All executable JavaScript and WebAssembly (`pkg/cs_web.js`, `pkg/cs_web_bg.wasm`, built from `crates/cs-web` in this open-source repository) are bundled inside the extension package. `content_security_policy` allows only `'self'` and `'wasm-unsafe-eval'` for the bundled WebAssembly module. Nothing is downloaded and executed in the extension context. (During a web-testing session, CDP `Runtime.evaluate` runs only inside the single session web page as part of Selenium/MCP web testing, never in the extension service worker or extension pages.)

- **Data usage disclosures (check ONLY these two):**
  - [x] **Website content** — During a paired session, page text/DOM snapshots, screenshots, and DevTools command results from the single session tab are sent end-to-end encrypted solely to the agent or test runner the user paired with their connection code.
  - [x] **User activity** — Only when the user clicks **Record** in the popup during a session, their clicks, selections, and non-password field input in the session tab (password inputs are replaced with `${PASSWORD}`) are sent end-to-end encrypted solely to that paired agent so it can replay them as Selenium IDE steps.
  - [ ] Personally identifiable information — *Unchecked*
  - [ ] Health information — *Unchecked*
  - [ ] Financial and payment information — *Unchecked*
  - [ ] Authentication information — *Unchecked* (device key & connection token stay in local extension storage; password inputs are masked as `${PASSWORD}` during recording)
  - [ ] Personal communications — *Unchecked*
  - [ ] Location — *Unchecked*
  - [ ] Web history — *Unchecked* (only the session tab's current URL/title is read during a session)
  - *Note on optional usage counts:* By default (`shareUsage: false`), no analytics or telemetry leave the device. Only if the user ticks "Share anonymous usage counts" in About → Privacy does the extension send anonymous counts (`session_allowed`, `test_finished`) with a random ID, extension version, and OS to `https://app.analite.dev/collect/batch` (never URLs, pages, sites, test names, or typed content). Turning it off deletes the random ID.

- **Limited Use certifications (check all three):**
  - [x] I do not sell or transfer user data to third parties, outside of the approved use cases.
  - [x] I do not use or transfer user data for purposes that are unrelated to my item's single purpose.
  - [x] I do not use or transfer user data to determine creditworthiness or for lending purposes.

- **Privacy policy URL:** `https://commonshell.com/browser-link/privacy/`

## Submit

1. Register/sign in to the Chrome Web Store Developer Dashboard (one-time $5 developer fee) and complete publisher/contact verification.
2. Upload `target/commonshell-browser-link-0.6.0.zip`.
3. Fill in the Store listing, Privacy practices, and Privacy policy URL (`https://commonshell.com/browser-link/privacy/`) from the sections above.
4. Upload 1280×800 (or 640×400) screenshots and confirm `icons/icon-128.png`.
5. Choose **Visibility: Public** (or **Unlisted** first if you want a private smoke test before flipping to Public) and submit for review.
6. Expect manual review (typically a few days to 1–2 weeks because of `debugger`).
