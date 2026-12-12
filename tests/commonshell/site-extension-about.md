# commonshell.com: Browser Link Chrome extension and About section

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-extension-about.side` (EA-1 desktop, EA-2 phone, run EA-2 with `--mobile`).
Static checks of the same page: `site/index.test.sh`.

Specs:
- **S1:** `#browser-link` presents the Commonshell Browser Link Chrome extension: lets an AI agent use one browser tab you approve (navigate, click, type, screenshot, record) over an end-to-end encrypted link through a relay that can't read the traffic, and runs Selenium `.side` web tests with live pass/fail.
- **S2:** `#browser-link` describes the extension as free and open source, links to `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension` ("Get it from GitHub"), and has no invented Chrome Web Store link.
- **S3:** `#about` leads with the mission ("We believe AI is good at building, but solid tests and a strong foundation are what raise the quality game." and Commonshell as a platform for building high-quality products with fewer and fewer tokens while sharing knowledge across the team), invites suggestions ("reach out to me on LinkedIn", plain text with no link until the real profile URL is known) and PRs for bug fixes on GitHub, then a short line on Ashish Chaudhari, a software engineer in Austin, Texas.
- **S4:** `#about` includes one line mentioning OpenAloud as another app of his ("reads your books aloud in natural on-device voices") with a link to `https://openaloud.com/`, and contains no sensitive personal details.
- **S6:** `#browser-link` makes clear it runs Selenium `.side` web tests remotely, from anywhere, with live pass/fail (heading, intro and a card).
- **S5:** Both sections lay out cleanly on desktop (3 extension cards in a row at 1280x900) and phone (cards stacked full width at 390x844, no sideways scroll, footer links inside window).

## EA-1. Desktop at 1280x900

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S1, S2 | Open `/`, set 1280x900, inspect `#browser-link`. | Heading names Commonshell Browser Link; copy covers Chrome extension, one approved tab, navigate/click/type/screenshot/record, end-to-end encrypted relay that can't read traffic, Selenium `.side` live pass/fail, and free and open source; "Get it from GitHub" links to `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension`; no Chrome Web Store link. | pass |
| 2 | S5 | Inspect `.ext-cards` layout at 1280x900. | 3 cards laid out side by side on one row inside the viewport, with no sideways scroll. | pass |
| 3 | S3, S4 | Inspect `#about`. | Heading "Our mission: raise the quality game."; the first paragraph is the mission statement; it then says Commonshell makes it easy to build high-quality products with fewer and fewer tokens and sharing knowledge across the team; "reach out to me on LinkedIn" is plain text (no linkedin.com link anywhere); "send PRs for any bug fixes" links the GitHub repo; the byline names Ashish Chaudhari, software engineer, Austin, Texas, after the mission; OpenAloud mentioned once with a link to `https://openaloud.com/`; no sensitive personal details. | pass |
| 4 | S6 | Read `#browser-link` heading, intro and cards. | Heading mentions running web tests remotely; intro says "run Selenium .side web tests remotely, from anywhere, with live pass/fail"; a "Remote .side tests, live pass/fail" card says tests run remotely with live pass/fail. | pass |

## EA-2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S5 | Open `/` at 390x844 (`--mobile`), inspect `#browser-link ul.ext-cards`. | All 3 cards stack full-width cleanly with no horizontal overflow. | pass |
| 2 | S5 | Scroll to `#about` and `footer`. | `#about` and the OpenAloud link fit inside the 390px viewport, and the page has no sideways scroll. | pass |
