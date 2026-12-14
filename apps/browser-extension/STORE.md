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
- **Summary (113 / 132 chars max; matches `manifest.json` `description`):**
  `Run web tests and let AI agents use one Chrome tab you approve, from anywhere, over an end-to-end encrypted link.`
- **Homepage URL:** `https://commonshell.com`
- **Support URL:** `https://github.com/ashishc/commonshell/issues`
- **Support email:** `ashish@commonshell.com`
- **Privacy policy URL:** `https://commonshell.com/browser-link/privacy/`
- **Detailed description:**

  Commonshell Browser Link lets you run Selenium `.side` web tests remotely and lets AI coding agents (Claude Code, Cursor, Codex, Kiro, Antigravity, or any MCP client) work in one Chrome tab you approve, from anywhere, over an end-to-end encrypted link.

  • Every session asks you first. An approval page names who is asking and what run it wants, and lets you choose the single tab it may use (or open a new blank tab). Deny, or close the page, and nothing runs.
  • One approved tab only. The extension cannot read your other tabs, and a run stops immediately if the tab closes or navigates outside allowed URLs (`http`, `https`, `file`, or `about:blank`).
  • Allowed sites control. Optionally restrict testing to specific domains and subdomains (for example `example.com, mysite.dev`).
  • Full access (off by default, opt-in at your own risk). Lets approved runs use any DevTools command in that single tab when advanced automation is needed.
  • Clear visual control. Chrome displays its debugging banner, the extension icon shows a `TEST` badge, Stop in the popup ends the session immediately, and New code revokes older connection codes.
  • Live test runner and step editor. While Commonshell runs a `.side` test remotely, the popup lists each step with live pass/fail status, or runs in a background tab ("Headless run") while you keep working. Open the built-in step editor to inspect, reorder, edit, import, or download `.side` files.
  • Record steps when an agent gets stuck. Click Record in the popup, perform the steps yourself in the approved tab, and the agent reads them (`browser_get_recording`) as Selenium IDE steps—or copy them as a `.side` test. Password fields are never recorded (replaced with `${PASSWORD}`).
  • End-to-end encrypted peer-to-peer link. Uses QUIC with TLS 1.3 (iroh) and a per-browser Ed25519 key. When a relay carries traffic through firewalls, it forwards encrypted packets only and cannot read them.
  • Four connection modes:
    1. This computer (`cs relay` on `127.0.0.1` — nothing leaves your computer)
    2. Over SSH (local relay + `ssh -R` tunnel to a machine you SSH into, via the optional Commonshell native helper or your own `ssh` command)
    3. Anywhere (public iroh relay operated by n0, forwarding ciphertext only)
    4. My relay (point to your own self-hosted iroh relay URL)

  Open source under Apache 2.0 (`https://github.com/ashishc/commonshell/tree/main/apps/browser-extension`). No ads, no affiliate code, and no analytics sent by default (optional anonymous session/test counts are off unless you opt in under Access → Privacy).

  Agent-side MCP server: `commonshell-browser-mcp` (`npx -y commonshell-browser-mcp`).
  Research behind `.side` test execution: `https://commonshell.com/research/test-tokens/`

## Store graphic assets

- **Store icon:** `icons/icon-128.png` (128×128 PNG, already in package).
- **Screenshots (required: at least 1, up to 5; 1280×800 PNG, 24-bit RGB no alpha — committed in `store-assets/`):**
  1. `store-assets/01-approval-page.png` — Approval page (`connect.html`) naming the requesting agent, tab picker, and Deny/Allow buttons.
  2. `store-assets/02-popup-ready.png` — Toolbar popup (`popup.html`) showing Ready state, connection mode selector, and connection code / MCP setup.
  3. `store-assets/03-active-test-run.png` — Approved tab mid-session showing Chrome's debugging banner, `TEST` badge, and live `.side` step pass/fail list in the popup.
  4. `store-assets/04-step-editor.png` — Built-in `.side` step editor (`editor.html`) with pass/fail indicators and edit/download controls.
- **Small promo tile (440×280 PNG/JPEG, no alpha):** optional.
- **Marquee promo tile (1400×560 PNG/JPEG, no alpha):** optional.

## Privacy practices tab (Chrome Web Store review form)

- **Single purpose description:**
  Let the user run remote Selenium `.side` web tests and allow AI agents they pair (using the extension's connection code) to interact with one browser tab the user explicitly approves for each session.

- **Permission justifications:**
  - `debugger`: Required to automate and inspect the single tab the user explicitly approves for a test or agent session via the Chrome DevTools Protocol (navigation, clicks, typing, DOM snapshot, screenshots, and recording user steps). It attaches only after the user clicks Allow on `connect.html` (which has a 400 ms arming delay), only to that one chosen tab, under a restricted CDP allow-list by default (excluding `Target.*`, `Browser.*`, `Storage.*`, `Fetch.*`, and cookie/response-body `Network.*` commands), and detaches immediately when the run ends, the user clicks Stop/Cancel, or the tab leaves allowed URLs.
  - `tabs`: Used to list open eligible tabs on the `connect.html` approval page so the user can choose one tab, open `connect.html`, a new blank test tab, or the local `.side` step editor (`editor.html`), read the approved tab's URL/title (`info`), and automatically terminate the session if the approved tab closes or navigates to a disallowed URL.
  - `storage`: Stores this browser's generated Ed25519 device key, connection code secret token, user preferences (connection mode, relay URL, allowed sites, headless toggle, full-access toggle, opt-in usage toggle), local session/test counts, and step editor drafts in `chrome.storage.local`, plus the active tab ID in `chrome.storage.session` so the debugger detaches cleanly after a service worker restart.
  - `alarms`: Runs a periodic 30-second alarm (`commonshell-link`) to restart the peer-to-peer listener if the Manifest V3 service worker stopped while idle, so the user's paired agent or test runner can reach the browser when needed.
  - `nativeMessaging`: Used only when the user chooses the optional "Over SSH" connection mode and clicks Connect in the popup. Connects exclusively to the local Commonshell CLI helper (`com.commonshell.browser_link`, installed by the user via `cs browser-link install`) to start and stop a local `127.0.0.1` relay and `ssh -R` reverse tunnel so agents on an SSH host can reach the browser without using a public relay. Not used in any other mode.

- **Host permissions:** None. No `<all_urls>`, no `http://*/*`, no `https://*/*`, no `scripting` permission, and no content scripts.

- **Are you using remote code?** **No.**
  - *Justification if asked:* All executable JavaScript and WebAssembly (`pkg/cs_web.js`, `pkg/cs_web_bg.wasm`, built from `crates/cs-web` in this open-source repository) are bundled inside the extension package. `content_security_policy` allows only `'self'` and `'wasm-unsafe-eval'` for the bundled WebAssembly module. Nothing is downloaded and executed in the extension context. (During an approved web-testing session, CDP `Runtime.evaluate` runs only inside the single user-approved web page as part of Selenium/MCP web testing, never in the extension service worker or extension pages.)

- **Data usage disclosures (check ONLY these two):**
  - [x] **Website content** — During a session the user explicitly approves, page text/DOM snapshots, screenshots, and DevTools command results from the single approved tab are sent end-to-end encrypted solely to the agent or test runner the user paired with their connection code.
  - [x] **User activity** — Only when the user clicks **Record** in the popup during an approved session, their clicks, selections, and non-password field input in the approved tab (password inputs are replaced with `${PASSWORD}`) are sent end-to-end encrypted solely to that paired agent so it can replay them as Selenium IDE steps.
  - [ ] Personally identifiable information — *Unchecked*
  - [ ] Health information — *Unchecked*
  - [ ] Financial and payment information — *Unchecked*
  - [ ] Authentication information — *Unchecked* (device key & connection token stay in local extension storage; password inputs are masked as `${PASSWORD}` during recording)
  - [ ] Personal communications — *Unchecked*
  - [ ] Location — *Unchecked*
  - [ ] Web history — *Unchecked* (only the single approved tab's current URL/title is read during an approved session)
  - *Note on optional usage counts:* By default (`shareUsage: false`), no analytics or telemetry leave the device. Only if the user ticks "Share anonymous usage counts" in Access → Privacy does the extension send anonymous counts (`session_allowed`, `test_finished`) with a random ID, extension version, and OS to `https://app.analite.dev/collect/batch` (never URLs, pages, sites, test names, or typed content). Turning it off deletes the random ID.

- **Limited Use certifications (check all three):**
  - [x] I do not sell or transfer user data to third parties, outside of the approved use cases.
  - [x] I do not use or transfer user data for purposes that are unrelated to my item's single purpose.
  - [x] I do not use or transfer user data to determine creditworthiness or for lending purposes.

- **Privacy policy URL:** `https://commonshell.com/browser-link/privacy/`

## Post-upload note (`nativeMessaging` ID)

`scripts/package-extension.sh` strips `"key"` from `manifest.json` so the Chrome Web Store assigns the permanent public extension ID. After uploading the zip to the Chrome Web Store dashboard (even before publishing), copy the assigned 32-character extension ID and add it alongside `"fgififcapjiaemdealhicdjabofplffh"` in `crates/cs-core/src/webtest/tunnel_host.rs` (`EXTENSION_IDS`) so `cs browser-link install` authorizes both the Chrome Web Store install and unpacked dev builds.

## Submit

1. Register/sign in to the Chrome Web Store Developer Dashboard (one-time $5 developer fee) and complete publisher/contact verification.
2. Upload `target/commonshell-browser-link-0.5.0.zip`.
3. Fill in the Store listing, Privacy practices, and Privacy policy URL (`https://commonshell.com/browser-link/privacy/`) from the sections above.
4. Upload 1280×800 (or 640×400) screenshots and confirm `icons/icon-128.png`.
5. Choose **Visibility: Public** (or **Unlisted** first if you want a private smoke test before flipping to Public) and submit for review.
6. Expect manual review (typically a few days to 1–2 weeks because of `debugger` and `nativeMessaging`).
