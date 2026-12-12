# commonshell.com: Browser Link Chrome extension and About section

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-extension-about.side` (EA-1 desktop, EA-2 phone, run EA-2 with `--mobile`).
Static checks of the same page: `site/index.test.sh`.

Specs:
- **S1:** `#browser-link` presents the Commonshell Browser Link Chrome extension: lets an AI agent use one browser tab you approve (navigate, click, type, screenshot, record) over an end-to-end encrypted link through a relay that can't read the traffic, and runs Selenium `.side` web tests with live pass/fail.
- **S2:** `#browser-link` describes the extension as free and open source, links to `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension` ("Get it from GitHub"), and has no invented Chrome Web Store link.
- **S3:** `#about` leads with the mission line ("Commonshell builds tools that support the work you care about. AI is good at building, but solid tests and a strong foundation determine the quality of what it builds."), then that Commonshell helps any software engineer build high-quality products with maximum token efficiency, sharing knowledge across the team, with "Bring your own coding agent" (Claude Code, Kiro or Antigravity); wording is strictly professional (no casual words such as "game"); invites suggestions and pull requests for bug fixes on GitHub, then a short line on Ashish Chaudhari, a software engineer in Austin, Texas, whose name links `https://www.linkedin.com/in/ashishpc/` (the only LinkedIn link on the page, used once).
- **S4:** `#about` includes one line mentioning OpenAloud as another app of his ("reads your books aloud in natural on-device voices") with a link to `https://openaloud.com/`, and contains no sensitive personal details.
- **S6:** `#browser-link` makes clear it runs Selenium `.side` web tests remotely, from anywhere, with live pass/fail (heading, intro and a card).
- **S7:** The hero and `#how` say "bring your own coding agent": Commonshell works with the agent you already use, Claude Code, Kiro or Antigravity.
- **S8:** `#how` and the FAQ "Which coding agents does it work with?" (and not the hero) state the Terminal vs Chat mode shared-memory caveat accurately to the app code: shared memory works in Terminal and Chat mode for Claude Code, Kiro and Antigravity, while other built-in ACP agents (such as Codex and OpenCode) get shared memory in Chat mode (Settings → General) and run as they do on their own in Terminal mode (the default).
- **S5:** Both sections lay out cleanly on desktop (3 extension cards in a row at 1280x900) and phone (cards stacked full width at 390x844, no sideways scroll, footer links inside window).

## EA-1. Desktop at 1280x900

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S1, S2 | Open `/`, set 1280x900, inspect `#browser-link`. | Heading "Run web tests remotely, in one Chrome tab you approve."; copy names Commonshell Browser Link and covers Chrome extension, one approved tab, navigate/click/type/screenshot/record, "end-to-end encrypted; the relay can't read it", installing it as an unpacked extension, Selenium `.side` live pass/fail, and free and open source; "Get it from GitHub" links to `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension`; no Chrome Web Store link. | pass |
| 2 | S5 | Inspect `.ext-cards` layout at 1280x900. | 3 cards laid out side by side on one row inside the viewport, with no sideways scroll. | pass |
| 3 | S3, S4 | Inspect `#about`. | Heading "Our mission: higher-quality software with maximum token efficiency."; the first paragraph is the mission and includes "Commonshell builds tools that support the work you care about."; it then says Commonshell helps any software engineer build high-quality products with maximum token efficiency, sharing knowledge across the team; no casual wording such as "game"; and "Bring your own coding agent"; "Suggestions and pull requests for bug fixes are welcome on GitHub" links the GitHub repo; the name "Ashish Chaudhari" links `https://www.linkedin.com/in/ashishpc/`, the only LinkedIn link on the page; the byline names Ashish Chaudhari, software engineer, Austin, Texas, after the mission; OpenAloud mentioned once with a link to `https://openaloud.com/`; no sensitive personal details. | pass |
| 4 | S6 | Read `#browser-link` heading, intro and cards. | Heading mentions running web tests remotely; intro says "run Selenium .side web tests remotely, from anywhere, with live pass/fail"; a "Remote .side tests, live pass/fail" card says tests run remotely with live pass/fail. | pass |
| 5 | S7 | Read the hero and `#how`. | Both say "Bring your own coding agent" and name Claude Code, Kiro and Antigravity. | pass |
| 6 | S8 | Read `.hero`, `#how p.mode-note`, and open the FAQ "Which coding agents does it work with?". | `.hero` does not contain the Terminal/Chat mode caveat; `#how p.mode-note` and the FAQ answer both state that shared memory works in Terminal and Chat mode for Claude Code, Kiro and Antigravity, while other built-in ACP agents (such as Codex and OpenCode) get shared memory in Chat mode and run as they do on their own in Terminal mode. | pass |

## EA-2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S5 | Open `/` at 390x844 (`--mobile`), inspect `#browser-link ul.ext-cards`. | All 3 cards stack full-width cleanly with no horizontal overflow. | pass |
| 2 | S5 | Scroll to `#about` and `footer`. | `#about` and the OpenAloud link fit inside the 390px viewport, and the page has no sideways scroll. | pass |
| 3 | S8 | Scroll to `#how p.mode-note` and open the FAQ "Which coding agents does it work with?" at 390x844. | Both are visible inside the 390px viewport with the mode caveat text and no horizontal overflow. | pass |
