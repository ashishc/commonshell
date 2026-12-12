# commonshell.com: Browser Link Chrome extension and About section

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-extension-about.side` (EA-1 desktop, EA-2 phone, run EA-2 with `--mobile`).
Static checks of the same page: `site/index.test.sh`.

Specs:
- **S1:** `#browser-link` presents the Commonshell Browser Link Chrome extension: lets an AI agent use one browser tab you approve (navigate, click, type, screenshot, record) over an end-to-end encrypted link through a relay that can't read the traffic, and runs Selenium `.side` web tests with live pass/fail.
- **S2:** `#browser-link` describes the extension as free and open source, links to `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension` ("Get it from GitHub"), and has no invented Chrome Web Store link.
- **S3:** `#about` introduces Ashish Chaudhari, a software engineer based in Austin, Texas, who builds tools that help people use AI effectively (with Commonshell as the main one), ships fast with AI, and cares about tests that must pass, privacy by design, and no hosted API where it is not needed.
- **S4:** `#about` includes one line mentioning OpenAloud as another app of his ("reads your books aloud in natural on-device voices") with a link to `https://openaloud.com/`, and contains no sensitive personal details.
- **S5:** Both sections lay out cleanly on desktop (3 extension cards in a row at 1280x900) and phone (cards stacked full width at 390x844, no sideways scroll, footer links inside window).

## EA-1. Desktop at 1280x900

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S1, S2 | Open `/`, set 1280x900, inspect `#browser-link`. | Heading names Commonshell Browser Link; copy covers Chrome extension, one approved tab, navigate/click/type/screenshot/record, end-to-end encrypted relay that can't read traffic, Selenium `.side` live pass/fail, and free and open source; "Get it from GitHub" links to `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension`; no Chrome Web Store link. | pass |
| 2 | S5 | Inspect `.ext-cards` layout at 1280x900. | 3 cards laid out side by side on one row inside the viewport, with no sideways scroll. | pass |
| 3 | S3, S4 | Inspect `#about`. | Mentions Ashish Chaudhari, Austin, Texas, software engineer, AI tools (Commonshell), ships fast with AI, tests that must pass, privacy by design, no hosted API; mentions OpenAloud once with a link to `https://openaloud.com/`; no sensitive personal details. | pass |

## EA-2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S5 | Open `/` at 390x844 (`--mobile`), inspect `#browser-link ul.ext-cards`. | All 3 cards stack full-width cleanly with no horizontal overflow. | pass |
| 2 | S5 | Scroll to `#about` and `footer`. | `#about` and the OpenAloud link fit inside the 390px viewport, and the page has no sideways scroll. | pass |
