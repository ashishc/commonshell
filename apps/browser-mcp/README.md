# commonshell-browser-mcp

An MCP server that lets an AI agent (Claude Code, Cursor, Codex, Kiro, any MCP
client) use a tab of a Chrome on any computer, through the **Commonshell
Browser Link** extension: like the Playwright MCP extension, but over the
internet on an end-to-end encrypted peer-to-peer link. The person at that
Chrome picks the tab and clicks Allow for every session.

## Set up

1. In the Chrome to use, install Commonshell Browser Link, click its icon and
   copy the setup it shows (it has the connection code in it).
2. Add the server to your agent. Claude Code:

   ```sh
   claude mcp add commonshell-browser -e COMMONSHELL_BROWSER_CODE=csb1.… -- npx -y commonshell-browser-mcp
   ```

   Other clients:

   ```json
   { "mcpServers": { "commonshell-browser": {
       "command": "npx", "args": ["-y", "commonshell-browser-mcp"],
       "env": { "COMMONSHELL_BROWSER_CODE": "csb1.…" } } } }
   ```

   Without the env, the agent calls `browser_connect {code}`.

Needs Node 22 or newer. Options: `--code <code>`, `--out <dir>` (where
screenshots and videos go; default the temp folder).

## Tools

| Tool | What it does |
|---|---|
| `browser_connect {code}` | Connect to the Chrome showing that code. |
| `browser_start {name?}` | Ask for a tab; the person picks one and clicks Allow (waits up to 3 min). Other tools call it for you. |
| `browser_navigate {url}` | Go to an http, https, file or about:blank URL. |
| `browser_snapshot` | URL, title, visible text and numbered interactive elements, from the DOM (no picture). Each element has its `.side` locator (`id=save`, `name=user`, `linkText=Show more`, …), unique on the page. |
| `browser_locate` | Check a `.side` locator: how many elements it matches (a step needs 1), visible or not, and a steadier locator for each. |
| `browser_click {ref \| target \| selector}` | Click an element (real mouse events). |
| `browser_type {ref \| target \| selector, text, submit?}` | Replace a field's text; `submit` presses Enter. |
| `browser_press_key {key}` | Enter, Tab, Escape, arrows, … or one character. |
| `browser_evaluate {expression}` | Run JavaScript in the page; its JSON value. |
| `browser_cdp {method, params?}` | A DevTools command; beyond Page, Runtime, DOM, Input, Emulation, Log, Overlay, CSS only with Full access on. |
| `browser_screenshot` | PNG of the viewport (returned and saved). |
| `browser_record_start {fps?}` / `browser_record_stop` | Record the tab; saves an MP4 (ffmpeg or macOS avconvert; else QuickTime .mov). |
| `browser_get_recording` | The steps the person recorded (Record in the extension's popup) as Selenium IDE commands and a `.side` test. Ask them to show you when you're stuck. |
| `browser_stop` | End the session; the tab stays open. |

## Security

The code is the address of that browser plus a secret; share it only with
agents you trust, and make a new one in the popup to cut them off. Even with
the code, nothing runs until the person clicks Allow, only in the one tab they
pick, under an allow-list of DevTools commands (no cookies, no other tabs, no
browser settings). The person can limit it to some sites, or turn on Full
access (any command and page in that tab, at their own risk). See the extension's PROTOCOL.md.

## Relays

The link needs a relay to connect the two peers through firewalls. By
default both sides use n0's public relays (a third party; they forward
encrypted packets only). If the person runs their own relay (`iroh-relay`;
the extension's popup shows how), its URL is in the connection code and
this server dials through it on its own.

"On this computer" (the popup's first choice) uses a relay on 127.0.0.1:3340,
so nothing goes over the internet. `cs test` starts it by itself; for this
server, keep `cs relay` running on the same computer.

"On a computer I SSH into" lets an agent on a dev desktop or server use this
browser with no relay on the internet: keep `cs relay` running next to
Chrome, SSH there with `ssh -R 127.0.0.1:3340:127.0.0.1:3340 <host>` (or
`RemoteForward 127.0.0.1:3340 127.0.0.1:3340` in `~/.ssh/config`), and run
the agent or `cs test` in that session with the code. Both ends stay on
127.0.0.1.

No server for your own relay? Run `cs relay` and expose it with a reverse
tunnel that needs no sign-in, e.g. `cloudflared tunnel --url
http://127.0.0.1:3340` (Cloudflare Quick Tunnels) or `ngrok http 3340`, then
use the https address under "Anywhere, through my relay".
