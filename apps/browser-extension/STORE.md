# Chrome Web Store listing

Package: `sh scripts/package-extension.sh` → `target/commonshell-browser-link-<version>.zip`
(the manifest without `key`; the store assigns the extension ID). Bump
`version` in manifest.json for every upload.

## Store listing

- **Name:** Commonshell Browser Link
- **Category:** Developer Tools
- **Language:** English
- **Summary (132 max):** Let AI agents use a tab you allow, from anywhere: browse, test, screenshot and record over an encrypted P2P link.
- **Description:**

  Commonshell Browser Link lets AI agents (Claude Code, Cursor, Codex, any
  MCP client) and Commonshell tests use a tab of this browser, like the
  Playwright extension, but from anywhere on the internet.

  • The popup shows your connection code and the one-line MCP setup to give
    an agent, plus the tools it gets: navigate, snapshot, click, type, keys,
    JavaScript, screenshots and video recording.
  • Every session asks you first. The page names who asks and why, and you
    pick the one tab it may use. Deny, or close the page, and nothing runs.
  • Only that tab. It can't see your other tabs, cookies or settings, and it
    stops if the tab leaves an http, https, file or about:blank page.
  • You choose the sites: list the domains it may use, or leave it open.
  • Full access (off unless you turn it on, at your own risk) lets agents
    use any DevTools command in the allowed tab, for advanced automation.
  • You stay in control. Chrome shows its debugging bar, the icon shows
    TEST, Stop in the popup ends the session, and New code cuts off
    everyone who had the old one.
  • Watch it or not: the test tab comes to the front with a banner naming
    each step, or tick "Do not show the working tab (Headless run)" and it
    runs in a background tab while you keep working.
  • See the test: while Commonshell runs a .side test, the popup lists its
    steps and marks each one as it passes or fails.
  • A step editor: click the test (or your recording) to open it full page:
    every step with its result, edit commands, targets and values, reorder,
    add or delete (with undo), open and download .side files.
  • Show the agent how: agent stuck? Click Record, do the steps yourself in
    the test tab, and the agent reads them (browser_get_recording) as
    Selenium IDE steps. Copy them as a .side test, too. Passwords aren't
    recorded.
  • End-to-end encrypted and peer to peer (QUIC with TLS 1.3; this browser
    is identified by its own key), and you can check it: the source is open.
    A relay may carry the traffic, but no server can read it.
  • Four ways to connect: on this computer (nothing goes over the
    internet), on a computer you SSH into (a reverse SSH tunnel, no relay
    on the internet), anywhere through a third-party public relay (n0, the makers
    of iroh, which only forwards encrypted packets), or anywhere through a
    relay you host (the popup shows the commands).

  Usage counts are off unless you turn them on (counts of sessions and
  tests only, with a random ID). Research behind it:
  https://commonshell.com/research/test-tokens/

  The agent side is the open-source MCP server `commonshell-browser-mcp`
  (npx). Free.

- **Screenshots (1280×800):** the Allow page, the popup with the code and agent setup,
  and a tab mid-session with the TEST badge.
- **Small promo tile (440×280):** optional.

## Privacy practices tab

- **Single purpose:** Let AI agents and web tests the user connects (with the
  connection code it shows) use one tab the user approves for each session.
- **Permission justifications:**
  - `debugger`: drives the one tab the user approved for a run (clicks,
    typing, navigation, reading the page, screenshots) with the Chrome
    DevTools Protocol, which is how the tests run. It attaches only after
    the user clicks Allow, only to that tab, under an allow-list of
    commands, and detaches when the run ends.
  - `tabs`: lists open tabs on the Allow page so the user can pick one,
    opens the Allow page and the test tab, and ends the run when that tab
    closes or leaves an allowed page.
  - `storage`: keeps this browser's device key and connection token, on this
    computer only.
  - `alarms`: restarts listening for connections every 30 seconds if it
    stopped.
- **Remote code:** No. All code is in the package (the link is WebAssembly
  built from the package's own source; nothing is downloaded and run).
- **Data usage:** check *Website content* (pages in the approved tab are read
  and screenshotted for the test and sent only to the agent the user
  connected and allowed) and *User activity* (when the user clicks Record,
  their clicks and typing in that tab, except passwords, are sent to that
  agent). Leave all other types unchecked. Usage counts (sessions and tests
  run, a random ID, the extension version and OS) are off until the user
  turns them on, and identify no one. Certify: not sold, not used for
  anything unrelated to the single purpose, not used for credit decisions.
- **Privacy policy URL:** host the text below, e.g.
  `https://commonshell.com/browser-link/privacy/`.

## Privacy policy

> **Commonshell Browser Link: privacy policy**
>
> Commonshell Browser Link lets AI agents and web tests you connect, with
> the connection code it shows you, use a tab of this browser that you allow.
>
> **What it keeps on your computer:** a device key that identifies this
> browser on the encrypted link, and the secret token in your connection
> code. They are stored in Chrome's extension storage and never leave your
> computer except as part of the connection code you share.
>
> **What it sends, and to whom:** only during a run you allowed, and only
> about the one tab you picked: the page's content, screenshots and the
> results of the agent's commands. They go only to the agent that asked
> for the session, end-to-end encrypted. To connect the two peers through
> firewalls, the link uses a relay: by default a third-party public relay run
> by n0 (number 0, the makers of iroh), or one you host. With "On this
> computer", the relay runs on your own computer and nothing leaves it. Relays
> forward encrypted bytes and can't read them. The
> extension has no ads, and no server can read your pages.
>
> **Recording:** only when you click Record, and only in the tab of a session
> you allowed: the steps you take there (clicks, what you type into fields,
> except passwords) go to that agent, so it can learn how. Stop recording
> whenever you want.
>
> **Usage counts:** off unless you tick "Share anonymous usage counts" in
> the popup. While it is on, the extension sends how many sessions and tests
> ran through it to our analytics (app.analite.dev), with a random ID, the
> extension version and your operating system. Turning it off deletes the
> ID. Never a page, URL, site, test name or anything you type.
>
> **What it never does:** read other tabs, run without your Allow, sell or
> share data, or use it for anything but the run you approved.
>
> **Your control:** Deny a run, click Stop in the toolbar popup, close the
> tab, or click New code in the popup so old codes stop working. Uninstalling the extension
> deletes everything it stored.
>
> Contact: <your support email>.

## Submit

Upload the zip, fill the tabs above, set **Visibility: Unlisted** for the
first review, submit. Expect a few days to a couple of weeks (the
`debugger` permission gets a closer look). The extension is free.
