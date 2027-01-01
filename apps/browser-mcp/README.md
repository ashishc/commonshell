# commonshell-browser-mcp

An MCP server that lets an AI agent (Claude Code, Cursor, Codex, Kiro, any MCP
client) use a tab of a Chrome on any computer, through the **Commonshell
Browser Link** extension: like the Playwright MCP extension, but over the
internet on an end-to-end encrypted peer-to-peer link. The connection code is
the key: whoever has it can start a session, in a new tab or an open one.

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
| `browser_start {name?}` | Start a session in a new tab (or an open one: `tab: "active"`, `urlContains`). Other tools call it for you, except after the person ended a session: then ask them first. |
| `browser_navigate {url}` | Go to a URL. |
| `browser_snapshot` | URL, title, visible text and numbered interactive elements, from the DOM (no picture). Each element has its `.side` locator (`id=save`, `name=user`, `linkText=Show more`, …), unique on the page. |
| `browser_locate` | Check a `.side` locator: how many elements it matches (a step needs 1), visible or not, and a steadier locator for each. |
| `browser_click {ref \| target \| selector}` | Click an element (real mouse events). Waits until it can be clicked; fails when it is disabled or covered; says which page, tab or dialog it led to. |
| `browser_type {ref \| target \| selector, text, submit?}` | Replace a field's text; `submit` presses Enter. |
| `browser_select {…, option}` | Pick an option of a dropdown. |
| `browser_hover` / `browser_upload {…, files}` | Point at an element; put files in a file field. |
| `browser_handle_dialog {accept?, text?}` | Answer an alert, confirm, prompt or "Leave site?" box. |
| `browser_wait {text \| gone \| target \| url}` | Wait for the page instead of pausing. |
| `browser_tabs {use?}` | Tabs the page opened: list them, switch. |
| `browser_console` / `browser_network {failed?}` | Console errors; requests with status and time. |
| `browser_resize {width, height, mobile?}` | A phone or other screen size; `reset` undoes it. |
| `browser_press_key {key}` | Enter, Tab, Escape, arrows, … or one character. |
| `browser_evaluate {expression}` | Run JavaScript in the page; its JSON value. |
| `browser_cdp {method, params?}` | Any DevTools command in the tab. |
| `browser_screenshot` | PNG of the viewport (returned and saved). |
| `browser_record_start {fps?}` / `browser_record_stop` | Record the tab; saves an MP4 (ffmpeg or macOS avconvert; else QuickTime .mov). |
| `browser_get_recording` | The steps the person recorded (Record in the extension's popup) as Selenium IDE commands and a `.side` test. Ask them to show you when you're stuck. |
| `browser_stop` | End the session; the tab stays open. |
| `browser_help` | The guide for agents (`GUIDE` in server.mjs), also sent as the MCP `instructions` on connect. |

## Security

The code is the address of that browser plus a secret; share it only with
agents you trust, and make a new one in the popup to cut them off. An agent
with the code has full control of its tab (any page and DevTools command,
cookies included) without asking. While it does, the toolbar icon
pulses with a USE badge, and the popup shows it with Stop and Remove. See the
extension's PROTOCOL.md.

## Relays

The link needs a relay to connect the two peers through firewalls. By
default both sides use n0's public relays (a third party; they forward
encrypted packets only). If the person runs their own relay (`iroh-relay`;
the extension's popup shows how), its URL is in the connection code and
this server dials through it on its own.

"On this computer" (the popup's first choice) uses a relay on 127.0.0.1:3340,
so nothing goes over the internet. The Commonshell app runs it while it is open,
and `cs test` starts it by itself; without either, keep `cs relay` running on
the same computer.

"On a computer I SSH into" lets an agent on a dev desktop or server use this
browser with no relay on the internet: keep the Commonshell app open (or
`cs relay` running) next to Chrome, SSH there with `ssh -R 127.0.0.1:3340:127.0.0.1:3340 <host>` (or
`RemoteForward 127.0.0.1:3340 127.0.0.1:3340` in `~/.ssh/config`), and run
the agent or `cs test` in that session with the code. Both ends stay on
127.0.0.1.

No server for your own relay? Run `cs relay` and expose it with a reverse
tunnel that needs no sign-in, e.g. `cloudflared tunnel --url
http://127.0.0.1:3340` (Cloudflare Quick Tunnels) or `ngrok http 3340`, then
use the https address under "Anywhere, through my relay".
