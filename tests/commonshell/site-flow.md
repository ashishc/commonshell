# commonshell.com: home page flow (team memory, testing, extensions, then the tray)

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-flow.side` (FL-1 desktop, FL-2 phone; run FL-2 with `--mobile`).

Specs:
- **S1:** After the hero (Mac and phone screenshots), the page goes: `#team-memory`, `#testing`, `#extensions`, `#features` (the tray), then the rest.
- **S2:** `#team-memory` shows the real memory graph (`/img/app-graph.png`), links the AWS Context study (aboutamazon.com, Dec 1, 2026), says the graph is kept on your computer and you choose where the encrypted backup goes, and names the encryption: Ed25519 device keys, iroh over QUIC and TLS 1.3, and XChaCha20-Poly1305 backups.
- **S3:** `#testing` gives the token study's figures (68–82% fewer testing tokens, 172–207M tokens and 16–24 agent-hours a month for a team of 10, 58 s vs 137 s per run), links `/research/test-tokens/`, and shows three screenshots of real runs, labelled Web, iOS and Android.
- **S4:** `#extensions` says what works today (custom agents in the New menu) and marks the rest "Planned": a Rust open-source seed project built with an agent, signing and registering, and sharing it free or selling it.
- **S5:** Every image in these sections has alt text, loads, and is lazy-loaded. Nothing scrolls sideways.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1 | Open `/` at 1280x900 and list the sections in `main` after `.hero`. | The first five are `team-memory`, `testing`, `extensions`, `features`, then the "Key facts" block (`proof`). |
| 2 | S2 | Read `#team-memory`. | `#team-h` reads "One fix, and the whole team's agents know it." It has `img[src="/img/app-graph.png"]`, a link to `https://www.aboutamazon.com/news/aws/aws-context-launches-free-context-graph-creation`, the words "kept on your computer" and "choose where the encrypted backup goes", and `ul.crypto` has 3 items naming Ed25519, QUIC and TLS 1.3 (with an iroh link), and XChaCha20-Poly1305. |
| 3 | S2 | Compare the text and the graph. | The text is left of the graph; the graph is no wider than 480px. |
| 4 | S3 | Read `#testing`. | `.stats` has 4 figures: "68–82%", "172–207M", "16–24 h", "58 s vs 137 s". There is a link to `/research/test-tokens/`. |
| 5 | S3 | Look at `figure.devices`. | Three images in order, `test-web.png`, `test-ios.png` and `test-android.png`, labelled Web, iOS and Android, sitting in one row: the web picture is wider than each phone. |
| 6 | S4 | Read `#extensions`. | `#ext-h` reads "Build your own extension, then share it or sell it." It says "Today:" with "custom agent" and "New menu", has a `.planned` tag reading "Planned", and the list mentions "seed project in Rust", "register" and "sell it". It shows `app-new-menu.png`, and that image is used only once on the page. |
| 7 | S5 | Check the images in the three sections. | Each has alt text, `loading="lazy"` and naturalWidth > 0 once scrolled into view. |
| 8 | S5 | Check the page width. | `scrollWidth` is not wider than the window. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 9 | S2 | Look at `#team-memory`. | The text sits above the graph; the 3 encryption cards are stacked, each full width. |
| 10 | S3 | Look at `figure.devices`. | The web screenshot is full width on its own row; the iOS and Android screenshots sit side by side under it. All stay inside the window. |
| 11 | S5 | Check the page width. | No sideways scroll. |
