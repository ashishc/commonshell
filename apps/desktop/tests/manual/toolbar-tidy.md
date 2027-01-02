# Toolbar tidy: no Sessions button, Browser and Phone under Tools, Browser pinnable, readable Update button

**Spec (user requests, 2026-11-19):**
- "the sessions button is not needed when the left panel is present remove sessions button form the desktop app."
- "Also move phone access and browser udner Tools."
- "Fix the update button color and text white text in light orange color is not visible clearly"
- "Also allow microborwser to be pinned in top menu."

- **S1:** The title bar has no Sessions button. The sidebar toggle (⌘B) is the way to sessions. ⌘O still opens the sessions list from the menu.
- **S2:** Browser and Phone access are not toolbar buttons. They are in the Tools menu, under "This Mac", after the apps.
- **S3:** While a test runs in the browser, or the browser is open, the Tools button shows it (highlight and in-use light), as the Browser button did.
- **S4:** The Update button's text is readable on the gold fill in light and dark themes (contrast at least 4.5:1).
- **S5:** Browser in the Tools menu has a pin, like the apps. Pinned, it gets its own toolbar button, which carries the in-use light and busy highlight instead of Tools. The pin is remembered (`cs.toolbar.browser`); unpinned by default.

Fixture: `npx vite` in apps/desktop (port 1420), title bar harness at `/tests/harness/knowledge.html?show=titlebar` (1100x700). The update button needs the app over the web bridge (`/?update=9.9.9`), see update-button-busy.side.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| TIDY-1 | S1 | Open the title bar harness. | No `sessions-button`. The sidebar toggle is in the sidebar harness (`?show=sidebar`). |
| TIDY-2 | S2 | Look at the toolbar. | No `microbrowser-toggle` and no `toolbar-phone` in the toolbar. |
| TIDY-3 | S2 | Click Tools. | After the apps comes a "This Mac" heading, then Browser and Phone access (then any installed plugins and "Plugins…", see plugins.md). |
| TIDY-4 | S2 | Click Browser in the menu. | The menu closes and the browser opens (`window.__opened` has `browser`). |
| TIDY-5 | S2 | Open Tools, click Phone access. | The menu closes and phone pairing opens (`phone`). |
| TIDY-6 | S3 | Open the harness with `&busy=1`. | The Tools button is highlighted (`bg-accent-soft`), has `tools-menu-busy` and a pulsing light (`tools-menu-led[data-led=pulse]`). In the menu, Browser says "a test is running". |
| TIDY-7 | S3 | Open the harness with `&browserOpen=1`. | Tools shows a steady light (`data-led=on`), not highlighted gold. |
| TIDY-8 | S3 | Open the harness with neither. | No light and no busy marker on Tools. |
| TIDY-9 | S4 | With an update ready, read the Update button's text and fill colours, in light and in dark. | Contrast is at least 4.5:1 in both. |
| TIDY-10 | S5 | Open the title bar harness with no saved pins, click Tools. | Browser has a pin (`tools-pin-browser`), not pinned (`aria-checked=false`). No `toolbar-browser` button. |
| TIDY-11 | S5 | Click Browser's pin. | The menu stays open, the pin shows pinned, and a Browser button (`toolbar-browser`) appears in the toolbar. |
| TIDY-12 | S5 | Click the Browser toolbar button. | It opens the browser (`window.__opened` has `browser`). |
| TIDY-13 | S5 | Reload with `&busy=1`. | Browser is still pinned. `toolbar-browser` is highlighted with a pulsing light (`toolbar-browser-led[data-led=pulse]`); Tools has no light and no busy marker. |
| TIDY-14 | S5 | Open Tools, click Browser's pin again. | The Browser toolbar button goes away and Tools shows the light again. |
