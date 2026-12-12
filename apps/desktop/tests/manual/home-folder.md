# Agents don't start in the home folder without asking

An agent reads the folder it starts in. Started in the home folder itself, that walks into
Photos, Music, Documents and Downloads, and macOS asks "Commonshell would like to access…"
for each one. So a tab whose folder is home waits behind a card and starts nothing until
the person picks.

Automated version: `apps/desktop/tests/home-folder.side`, run by `scripts/test-home-folder-ui.sh`
(test bridge, `HOME` pointed at a temp folder with a `shop` folder in it, a stand-in `claude`,
terminal mode, no default folder, so a new tab opens in home).

Specs:
- **H1:** A tab in the home folder itself starts no agent. It shows "Start in your home folder?" with three
  options: "Open a project folder instead", "Start here this time", "Always start agents in my home folder".
  This holds in terminal mode too, where the card sits above the terminal.
- **H2:** "Open a project folder instead" asks for a folder and opens a new tab there. That tab starts
  without the card; the home tab keeps waiting.
- **H3:** "Start here this time" starts that tab. Another tab in home still asks.
- **H4:** "Always…" starts the tab and turns on Settings → General → "Start agents in the home folder".
  New tabs in home then start without asking. Turning the switch off brings the card back.
- **H5:** Folders inside home (e.g. `~/shop`) and shell tabs never get the card.
- **H6:** The folder box keeps the focus once it has it: the terminal's own focus, which waits for the
  next animation frame, does not take it back even when that frame comes late (a busy machine).

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | H1 | Open `/` at 1100x760 and click New session (`start-first`). | `session-tab-0` is there. `terminal-prompt` reads "Start in your home folder?" and has 3 `terminal-prompt-option` buttons, the first "Open a project folder instead". |
| 2 | H2 | Click "Open a project folder instead". | `home-folder-input` appears, focused; nothing else changes. |
| 3 | H2 | Type `~/shop` and click "Open in a new tab" (`home-folder-open`). | `session-tab-1` appears, titled "shop", and is the active tab. It shows no `terminal-prompt`. |
| 4 | H2, H3 | Click `session-tab-0`. Then click "Start here this time". | The card was still there; after the click `terminal-prompt` is gone. |
| 5 | H3 | Click `session-new`. | `session-tab-2` shows the card again. |
| 6 | H4 | Click "Always start agents in my home folder". | The card is gone. |
| 7 | H4 | Click `session-new`. | `session-tab-3` starts with no card. |
| 8 | H4 | Open Settings (`view-settings`). | `allow-home` is a switch with `aria-checked="true"`. |
| 9 | H4 | Click `allow-home`, then `settings-save`. Click `session-new`. | Settings close; `session-tab-4` shows the card again. |
| 10 | H5 | Open a shell tab (`shell-new` in the New menu). | `session-tab-5` has no card. |
| 11 | H6 | Make animation frames run 3 s late (patch `requestAnimationFrame`). Click `session-new`, then "Open a project folder instead" on its card. Wait 4 s. | `home-folder-input` in `session-active` is still the focused element. |
