# commonshell.com: home page flow (section order, team memory, testing, final call to action)

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-flow.side` (FL-1 desktop, FL-2 phone; run FL-2 with `--mobile`).

Specs:
- **S1:** After the hero (Mac and phone screenshots), the page goes: key facts (`proof`), `#before-after`, `#how`, `#benefits`, `#team-memory`, `#testing`, `#browser-link`, `#features`, then privacy, requirements, install, FAQ, `#about` and the final call to action (`#download`). There is no `#extensions` section and no "sell it".
- **S2:** `#team-memory` shows the real memory graph (`/img/app-graph.png`), frames the AWS/BBVA figures as "Others have found the same" with a link to aboutamazon.com (no date in the running text), says sync is "end-to-end encrypted; the relay can't read it", has the `#security` anchor, says the graph is kept on your computer and you choose where the encrypted backup goes, and names the encryption: Ed25519 device keys, iroh over QUIC and TLS 1.3, and XChaCha20-Poly1305 backups.
- **S3:** `#testing` leads with the token study's measured figures (68–82% fewer testing tokens, 3.8x fewer tokens per regression run, 2.4x faster per regression run); the team-of-10 figures (172–207M tokens, 16–24 agent-hours a month) are in the caption as a projection from one machine. It links `/research/test-tokens/`, and shows three screenshots of real runs, labelled Web, iOS and Android.
- **S4:** Custom agents are a tile in `#features` ("Custom agents": New menu, Claude Code, Kiro or Antigravity, extensions planned), not their own section.
- **S6:** The final call to action (`#download`) reads "Start your next session with what the last one learned.", with Download for macOS as the primary button and Download for Windows and Read the research as secondary ones. On Windows a small script makes the Windows download primary. The header nav has About (`#about`) and Download (`#download`).
- **S5:** Every image in these sections has alt text, loads, and is lazy-loaded. Nothing scrolls sideways.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1 | Open `/` at 1280x900 and list the sections in `main` after `.hero`. | The first eight are `proof`, `before-after`, `how`, `benefits`, `team-memory`, `testing`, `browser-link`, `features`. |
| 2 | S2 | Read `#team-memory`. | `#team-h` reads "One fix, and the whole team's agents know it." It has `img[src="/img/app-graph.png"]`, a link to `https://www.aboutamazon.com/news/aws/aws-context-launches-free-context-graph-creation`, the words "kept on your computer", "choose where the encrypted backup goes", "end-to-end encrypted; the relay can't read it" and "Others have found the same", no "Dec 1, 2026", a `#security` element, and `ul.crypto` has 3 items naming Ed25519, QUIC and TLS 1.3 (with an iroh link), and XChaCha20-Poly1305. |
| 3 | S2 | Compare the text and the graph. | The text is left of the graph; the graph is no wider than 480px. |
| 4 | S3 | Read `#testing`. | `.stats` has 3 figures: "68–82%", "3.8x", "2.4x". The caption says "projection from that one machine, a team of 10" with 172–207M and 16–24 agent-hours. There is a link to `/research/test-tokens/`. |
| 5 | S3 | Look at `figure.devices`. | Three images in order, `test-web.png`, `test-ios.png` and `test-android.png`, labelled Web, iOS and Android, sitting in one row: the web picture is wider than each phone. |
| 6 | S4 | Look for `#extensions` and read the "Custom agents" tile in `#features`. | There is no `#extensions` section and no "sell it" on the page. The tile mentions "New menu", "Claude Code, Kiro or Antigravity" and "planned". |
| 7 | S5 | Check the images in `#team-memory` and `#testing`. | Each has alt text, `loading="lazy"` and naturalWidth > 0 once scrolled into view. |
| 8 | S5 | Check the page width. | `scrollWidth` is not wider than the window. |
| 8a | S6 | Read `#download` and the header nav. | Heading "Start your next session with what the last one learned."; the primary button (`.btn-primary`) is "Download for macOS" (this runs on a Mac), followed by "Download for Windows" and "Read the research" as ghost buttons. The nav has visible "About" (`#about`) and "Download" (`#download`) links. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 9 | S2 | Look at `#team-memory`. | The text sits above the graph; the 3 encryption cards are stacked, each full width. |
| 10 | S3 | Look at `figure.devices`. | The web screenshot is full width on its own row; the iOS and Android screenshots sit side by side under it. All stay inside the window. |
| 11a | S6 | Look at the header nav and `#download`. | The visible nav links are About, GitHub and Download, and the nav fits in the window; the final buttons stay inside the window. |
| 11 | S5 | Check the page width. | No sideways scroll. |
