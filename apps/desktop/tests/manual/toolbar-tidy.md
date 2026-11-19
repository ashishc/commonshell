# Toolbar tidy: no Sessions button, Browser and Phone under Tools, readable Update button

**Spec (user requests, 2026-11-19):**
- "the sessions button is not needed when the left panel is present remove sessions button form the desktop app."
- "Also move phone access and browser udner Tools."
- "Fix the update button color and text white text in light orange color is not visible clearly"

- **S1:** The title bar has no Sessions button. The sidebar toggle (⌘B) is the way to sessions. ⌘O still opens the sessions list from the menu.
- **S2:** Browser and Phone access are not toolbar buttons. They are in the Tools menu, under "This Mac", after the apps.
- **S3:** While a test runs in the browser, or the browser is open, the Tools button shows it (highlight and in-use light), as the Browser button did.
- **S4:** The Update button's text is readable on the gold fill in light and dark themes (contrast at least 4.5:1).

Fixture: `npx vite` in apps/desktop (port 1420), title bar harness at `/tests/harness/knowledge.html?show=titlebar` (1100x700). The update button needs the app over the web bridge (`/?update=9.9.9`), see update-button-busy.side.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| TIDY-1 | S1 | Open the title bar harness. | No `sessions-button`. The sidebar toggle is in the sidebar harness (`?show=sidebar`). |
| TIDY-2 | S2 | Look at the toolbar. | No `microbrowser-toggle` and no `toolbar-phone` in the toolbar. |
| TIDY-3 | S2 | Click Tools. | After the apps comes a "This Mac" heading, then Browser and Phone access. |
| TIDY-4 | S2 | Click Browser in the menu. | The menu closes and the browser opens (`window.__opened` has `browser`). |
| TIDY-5 | S2 | Open Tools, click Phone access. | The menu closes and phone pairing opens (`phone`). |
| TIDY-6 | S3 | Open the harness with `&busy=1`. | The Tools button is highlighted (`bg-accent-soft`), has `tools-menu-busy` and a pulsing light (`tools-menu-led[data-led=pulse]`). In the menu, Browser says "a test is running". |
| TIDY-7 | S3 | Open the harness with `&browserOpen=1`. | Tools shows a steady light (`data-led=on`), not highlighted gold. |
| TIDY-8 | S3 | Open the harness with neither. | No light and no busy marker on Tools. |
| TIDY-9 | S4 | With an update ready, read the Update button's text and fill colours, in light and in dark. | Contrast is at least 4.5:1 in both. |
