# Sessions sidebar: active and past sessions, deep search

**Spec (user request, 2026-11-19):** "Add the left panel for sessions. Top part shows active sessions, bottom part shows past sessions with deep search ability."

- **S1:** A left sidebar in the desktop window, resizable and collapsible. ⌘B (and a toolbar button) shows and hides it. Its width and open state are kept in localStorage (`cs.sidebar.width`, `cs.sidebar.open`).
- **S2:** Top, Active: the open tabs with their LED status (the same `STATUS_DOT`/`STATUS_LABEL` as the tabs), title, folder, and engine or branch badges. Clicking one selects that tab. Close and rename (double-click) work as on the tabs.
- **S3:** Bottom, Past: closed sessions (`Manager::history`). Clicking one reopens it.
- **S4:** Deep search in Past searches inside conversations (Claude Code transcripts, Kiro chats), not only titles. Each result shows the session, a snippet with the match highlighted, and the date; clicking reopens it. Typing is debounced (200 ms).
- **S5:** The search runs on the Mac (`history_search`), capped, without loading transcripts into the UI, and is fast on hundreds of MB-sized transcripts.
- **S6:** The phone's Sessions screen (History) has the same deep search, over the phone link (`history_search` is in `PHONE_COMMANDS`, read only).
- **S7:** The Sessions dropdown and ⌘O stay.

Fixtures: `npx vite --host 127.0.0.1 --port <free>` in apps/desktop. Desktop: `/tests/harness/knowledge.html?show=sidebar` (add `&theme=dark` for dark) at 1280x800 and 900x800; the harness has four open sessions (Orders API busy; Docs site on Kiro, done; Fix login in a worktree on branch `cs/fix-login`, waiting; a zsh shell) and three closed ones whose conversations mention "payment", "Safari" and "changelog". Clicks are recorded in `window.__sidebar`, searches the Mac was asked in `window.__historySearchCalls`. Phone: `/tests/harness/phone.html` at 390x844 (its fake Mac answers `history_search` and records reopens in `fake.reopened`). Backend: `cargo test -p cs-session --lib history_search`, timing with `--release ... history_search_timing -- --ignored --nocapture`.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| SB-1 | S1 | Open the sidebar harness with empty localStorage. | The sidebar (`sessions-sidebar`) is on the left at 260 px, under the title bar. The tab row starts with a sidebar button (`sidebar-toggle`, pressed), before the tabs. |
| SB-2 | S1 | Press ⌘B (in a .side test: a dispatched `keydown` with `metaKey`, since the runner has no Meta key). | The sidebar hides; the main area takes the width. `cs.sidebar.open` is `0`. Press ⌘B again: it is back, `1`. |
| SB-3 | S1 | Click the sidebar button at the start of the tab row, then the hide button inside the sidebar (`sidebar-hide`). | Each toggles it the same way. |
| SB-4 | S1 | Drag the right edge (`sidebar-resize`) 80 px to the right. | The sidebar is about 340 px wide; `cs.sidebar.width` holds it. It never goes under 200 or over 440 px. Double-click the edge: back to 260. |
| SB-5 | S1 | Hide the sidebar, set width 320, reload. | It stays hidden; shown again it is 320 px wide. |
| SB-6 | S2 | Look at Active. | "Active · 4". Rows in tab order, each with an LED: Orders API `data-led=busy`, Docs site `done`, Fix login `waiting`, zsh `ready`. Docs site has a KIRO badge, Fix login a branch `cs/fix-login`, zsh a terminal icon. Each shows its folder (`~`-style). |
| SB-7 | S2 | Click Docs site. | It is selected (`select:b` in `__sidebar`), marked current in the sidebar, and the tab bar shows it selected. |
| SB-8 | S2 | Double-click Orders API, type `Orders v2`, Enter. | The title changes in the sidebar and in the tab bar (`rename:a:Orders v2`). Escape while renaming keeps the old title. |
| SB-9 | S2 | Hover zsh, click its × (`sidebar-close-3`). | It is closed (`close:d`): gone from Active and from the tabs. "Active · 3". |
| SB-10 | S3 | Look at Past. | "Past · 3": Login refactor, Checkout flake, Kiro: docs tidy (KIRO badge), newest first, each with when and its first prompt. |
| SB-11 | S3 | Click Checkout flake. | `reopen:h2` is recorded. |
| SB-12 | S4 | Type `payment` in the Past search box (`sidebar-search`). | After a short pause, results (`history-hit`) for Checkout flake (snippet "…The Payment mock…" with "Payment" marked) and Kiro: docs tidy ("…link the payment docs" with "payment" marked), each with a date. The Past list is replaced by the results; a summary says how many sessions mention it. |
| SB-13 | S4 | Type `safari` (in a word that's not in any title). | Login refactor is found by its reply, so the search looks inside conversations, not only titles. |
| SB-14 | S4 | Type `zzz-nothing`. | "No past session mentions “zzz-nothing”." |
| SB-15 | S4 | Type `checkout` quickly, one key at a time. | Only one search reaches the Mac for the finished word (debounce): `__historySearchCalls` ends with a single `checkout` and holds no partial words typed within 200 ms of each other. |
| SB-16 | S4 | Click a result. | That session reopens (`reopen:<id>`). Clear the search (×): the Past list is back. |
| SB-17 | S5 | Rust: `history_search` tests, then the timing test on a synthetic history of 300 transcripts of about 1 MB. | Tests pass: matches inside what was said (not tool calls or JSON keys), case-insensitive, quotes and non-ASCII found, results capped at the limit and newest kept. Timing: a full scan with no match well under a second. |
| SB-18 | S6 | `/tests/harness/phone.html` at 390x844: open the Sessions sheet, History. Type `secure` in `phone-history-search`. | Login refactor shows with its reply as the snippet, "Secure" marked, and a date ("1 session mentions …"); tapping it reopens it (`fake.reopened`). Clearing the box (×) shows the History list again. Active has no search box. |
| SB-19 | S6 | Rust (cs-remote): `phone_continues_a_session_over_the_p2p_link`. | `history_search` answers over the link; `write` and `set_settings` are still refused. |
| SB-20 | S7 | In the sidebar harness, the Sessions button and ⌘O. | The Sessions button is still in the title bar. (In the app ⌘O still opens the dropdown.) |
| SB-21 | S1, S2 | Screenshots at 1280 and 900 px, light and dark. | Text is readable in both themes (no `text-muted` on text), LEDs and badges visible, nothing overflows, the main area keeps room at 900 px. |
