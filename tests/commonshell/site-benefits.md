# commonshell.com: benefit-led hero, before/after and "What you get" with real screenshots

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-benefits.side` (SB-1 desktop, SB-2 phone, run SB-2 with `--mobile`).

Specs:
- **S1:** The hero leads with what the visitor gets ("Stop re-explaining your project to your coding agent."), keeps both download buttons, and says plainly what's needed (bring your own coding agent, Claude Code or Kiro, with your own account).
- **S2:** The hero shows real screenshots, not an illustration: the Mac app with the phone web app overlapping it. The old "Illustration … Not a screenshot." figure is gone.
- **S3:** A before/after block ("Without it" / "With Commonshell") replaces "The problem" section.
- **S4:** "What you get" (`#benefits`) has three rows, each a plain-language benefit next to the real screenshot that shows it: starts informed (desktop chat), what it learned (Memory screen), phone (phone session list). Custom agents (New menu) moved to `#extensions` (see `site-flow.md`). Rows alternate sides on desktop and stack on phones.
- **S6:** The feature tray (`#features`, "Everything else, in one tray.") comes after `#team-memory`, `#testing` and `#extensions` (see `site-flow.md`), and before "Facts, not promises" and the before/after block.
- **S5:** Every screenshot has alt text, loads (non-zero natural width), and is lazy-loaded except the hero's. Nothing makes the page scroll sideways, at desktop or phone width.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1 | Open `/` at 1280x900. Read the hero. | `h1` reads "Stop re-explaining your project to your coding agent." The Download for macOS and Download for Windows buttons are there; the note under them starts "Free preview", says "Bring your own coding agent" (Claude Code or Kiro, "with your own account") and still links "How to install". |
| 2 | S2 | Look at the hero picture (`figure.hero-shots`). | It holds two images: `img.shot-mac` (src `/img/app-desktop.png`) and `img.shot-phone` (src `/img/app-phone-chat.png`); the phone overlaps the bottom right of the Mac window. Both images have loaded. A callout (`.recall-tag`) reads "Remembered from earlier sessions" and sits inside the Mac image, over the line where the agent recalls the project's learnings. The caption (`figcaption`) does not run under the phone. "Not a screenshot" does not appear on the page. |
| 3 | S3 | Scroll to the before/after block (`#before-after`). | Two columns: "Without it" and "With Commonshell", each with 4 points. There is no `#problem-h`. |
| 4 | S4 | Scroll to `#benefits`. | Heading "Less repeating yourself. More finished work."; 3 rows (`.benefit`) with titles in order: "It starts where the last session stopped", "See what it learned, and how far to trust it", "Step away. Your sessions come with you.". Each row has one screenshot (`app-desktop`, `app-memory`, `app-phone-list`). |
| 5 | S4 | Compare rows 1 and 2. | Row 1's text is left of its picture; row 2's text is right of its picture (alternating). |
| 6 | S5 | Check every `img` in the hero and `#benefits`. | Each has non-empty alt text and naturalWidth > 0; those in `#benefits` have `loading="lazy"`, the hero's don't. |
| 7 | S5 | Check the page width. | `scrollWidth` is not wider than the window. |
| 7a | S6 | Look at what follows the hero. | After `.hero` in `main` come `#team-memory`, `#testing`, `#extensions`, `#features`, then the "Facts, not promises" block, then `#before-after`, then `#benefits`. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 8 | S2 | Open `/` at 390x844. Look at the hero picture. | The Mac screenshot fits the width; the phone screenshot sits over its lower right corner and stays inside the window; the callout stays inside the window and the caption does not run under the phone. |
| 9 | S4 | Look at `#benefits`. | Each row is stacked: text above its picture, both full width. |
| 10 | S5 | Check the page width. | No sideways scroll. |
