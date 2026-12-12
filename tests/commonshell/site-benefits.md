# commonshell.com: benefit-led hero, before/after and "What you get" with real screenshots

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-benefits.side` (SB-1 desktop, SB-2 phone, run SB-2 with `--mobile`).

Specs:
- **S1:** The hero leads with what the visitor gets ("Stop re-explaining your project to your coding agent."), keeps both download buttons and "See how it works", and says plainly that you bring your own coding agent: the eyebrow reads "Bring your own coding agent · works with Claude Code, Kiro and Antigravity today". The lead is one short paragraph that starts "Commonshell is an open-source desktop app for Mac, Windows and Linux that gives your coding agent a memory you own." and ends "Switch agents, say to Antigravity, and your memory comes with you." Platforms and the free preview share one line. On desktop the three hero buttons sit side by side in one row with "Download for macOS" primary; on phones (390px and narrower, e.g. 320px) they stack cleanly in one column with equal full width, centered text, no overlap, no single-button wrapping, and the primary download first on top.
- **S2:** The hero shows real screenshots, not an illustration: the Mac app with the phone web app overlapping it. The old "Illustration … Not a screenshot." figure is gone.
- **S3:** A before/after block ("Without it" / "With Commonshell") replaces "The problem" section.
- **S4:** "What you get" (`#benefits`) has two rows, each a plain-language benefit next to the real screenshot that shows it: what it learned (Memory screen) and phone (phone session list). It does not reuse the hero screenshot. Custom agents (New menu) are a tile in `#features` (see `site-flow.md`). Rows alternate sides on desktop and stack on phones.
- **S6:** After the hero the page goes: key facts, Why it helps (`#before-after`), How it works, What you get, Team memory, Testing, Browser Link, Features, Privacy, Requirements, Install, FAQ, About, final call to action (`#download`).
- **S5:** Every screenshot has alt text, loads (non-zero natural width), and is lazy-loaded except the hero's. Nothing makes the page scroll sideways, at desktop or phone width.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1 | Open `/` at 1280x900. Read the hero. | `h1` reads "Stop re-explaining your project to your coding agent." The three hero buttons ("Download for macOS" primary, "Download for Windows", "See how it works") sit side by side on one row without overlapping; the eyebrow and lead read as in S1, there is no second hero paragraph; the one note under the buttons starts "Free preview", names macOS 13+, Windows 10 and 11 and Linux (build from source), and links "How to install". There is no separate `ul.platforms`. |
| 2 | S2 | Look at the hero picture (`figure.hero-shots`). | It holds two images: `img.shot-mac` (src `/img/app-desktop.png`) and `img.shot-phone` (src `/img/app-phone-chat.png`); the phone overlaps the bottom right of the Mac window. Both images have loaded. A callout (`.recall-tag`) reads "Remembered from earlier sessions" and sits inside the Mac image, over the line where the agent recalls the project's learnings. The caption (`figcaption`) does not run under the phone. "Not a screenshot" does not appear on the page. |
| 3 | S3 | Scroll to the before/after block (`#before-after`). | Two columns: "Without it" and "With Commonshell", each with 4 points. There is no `#problem-h`. |
| 4 | S4 | Scroll to `#benefits`. | Heading "Less repeating yourself. More finished work."; 2 rows (`.benefit`) with titles in order: "See what it learned, and how far to trust it", "Step away. Check on it from your phone.". Each row has one screenshot (`app-memory`, `app-phone-list`). |
| 5 | S4 | Compare rows 1 and 2. | Row 1's text is left of its picture; row 2's text is right of its picture (alternating). |
| 6 | S5 | Check every `img` in the hero and `#benefits`. | Each has non-empty alt text and naturalWidth > 0; those in `#benefits` have `loading="lazy"`, the hero's don't. |
| 7 | S5 | Check the page width. | `scrollWidth` is not wider than the window. |
| 7a | S6 | Look at what follows the hero. | After `.hero` in `main` come, in order: `proof` (key facts), `before-after`, `how`, `benefits`, `team-memory`, `testing`, `browser-link`, `features`, `privacy-h`, `req-h`, `install`, `faq-h`, `about`, `download`. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 8 | S2 | Open `/` at 390x844. Look at the hero picture. | The Mac screenshot fits the width; the phone screenshot sits over its lower right corner and stays inside the window; the callout stays inside the window and the caption does not run under the phone. |
| 8a | S1 | At 390x844, inspect the three hero buttons (`.hero .actions a`). | "Download for macOS" (`.btn-primary`) is first on top, followed by "Download for Windows" and "See how it works". All three stack vertically with no overlap, share the same left edge and full container width, stay inside the viewport, have centered text, and each fits on a single line (equal height). |
| 8b | S1 | Check `.hero .actions a` at narrow 320x568 width. | All three buttons still stack cleanly at full container width with equal width/height, primary first, no overlap, no single-button wrapping, and all within the 320px viewport. |
| 9 | S4 | Look at `#benefits`. | Each row is stacked: text above its picture, both full width. |
| 10 | S5 | Check the page width. | No sideways scroll. |
