# Tools menu: every app, pin to toolbar, same apps on the phone

**Spec (user request, 2026-11-19):** "In the tools dropdown add the pin to toolbar option and move all the apps to top. Also ensure apps UI is automatically shared on phone."

- **S1:** The Tools dropdown lists every app (the `APPS` list), at the top of the menu.
- **S2:** Each app in the dropdown has a "pin to toolbar" option. A pinned app gets its own toolbar button; unpinning removes the button.
- **S3:** Pins are remembered across restarts. Assistant, Files and Settings are pinned by default.
- **S4:** Every app in the Tools menu is also on the phone, in Apps or as a bottom tab, with no extra wiring.

Fixture: `npx vite` in apps/desktop (port 1420); desktop at `/tests/harness/knowledge.html?show=titlebar` (1280x800), phone at `/tests/harness/phone.html` (390x844). Clear `cs.toolbar.pins` in localStorage before TOOLS-1.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| TOOLS-1 | S1 | Open the title bar harness. Click Tools. | The menu starts with an "Apps" heading. It lists Assistant, Projects, Schedule, Memory, Team, Files, Usage, Settings in that order, each with its icon and hint. |
| TOOLS-2 | S3 | Look at the toolbar with no saved pins. | Files (`files-toggle`) and Settings (`view-settings`) buttons are there, and Assistant (`toolbar-app-assistant`). No other app has a toolbar button. In the menu, the pins of Assistant, Files and Settings show as pinned (`aria-checked=true`), the others not. |
| TOOLS-3 | S2 | Open Tools, click the pin on Memory. | The menu stays open and Memory's pin shows as pinned. A Memory button (`toolbar-app-memory`) appears in the toolbar. |
| TOOLS-4 | S2 | Click the Memory toolbar button. | It opens Memory (the harness counts it in `window.__opened`). |
| TOOLS-5 | S2 | Open Tools, click the pin on Files. | The Files toolbar button goes away. Files is still listed in the menu. |
| TOOLS-6 | S2 | Click Projects' name (not its pin) in the menu. | The menu closes and Projects opens. |
| TOOLS-7 | S3 | Reload the page. | Memory is still on the toolbar, Files is still off, and Settings is still on. |
| TOOLS-8 | S4 | Open the phone harness, tap Apps. | Schedule, Memory, Team, Files, Usage and Settings have tiles; Assistant and Projects are bottom tabs. Together they are every app in the Tools menu. |
| TOOLS-9 | S4 | Tap each tile. | Each opens its own screen (`phone-app-screen-<id>`) with a way back. |
