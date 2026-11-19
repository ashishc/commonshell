# Chat mode: manual test cases

Run against the test bridge (real UI, real sessions). Each step says what to do and what
you should see. If the page's own floating Microbrowser panel covers a button, close it
with the title bar's Browser button first. Automated versions: `agents.side` (stand-in ACP agent,
`scripts/test-agents-ui.sh`) and `mode-switch.side` (real Claude Code and Kiro,
`scripts/test-mode-switch-ui.sh`, only in `scripts/test-all.sh --with-agents`).
In A2 the automation checks the labels start with each name (an engine that isn't installed
adds "not installed"). In F23 the stand-in agent replays a fixed history ("earlier question",
"earlier answer") when a session is loaded, so that is the earlier chat it checks for.

## A. Trust a folder before a chat agent starts (stand-in agent, fresh folder)

Setup: `scripts/test-agents-ui.sh` state (mode chat, a "Fake agent" engine, a new folder).

1. Open the app. The title bar shows the agent menu.
2. Open the agent menu. "Fake agent", "Claude Code" and "OpenCode" are listed.
3. Pick "Fake agent". A tab labelled FAKE opens.
4. The tab shows a card: "Do you trust the files in this folder?", the folder path, and
   two buttons: "Yes, I trust this folder" and "No, don't start". The message box says
   "Answer above to continue" and there is no Send button.
5. Click "Yes, I trust this folder". The card goes away; the box says "Starting Fake…",
   then "Ask Fake…".

## B. Permission card names the agent and what it asks

6. Type "make a file" and press Enter. The box clears and a reply streams in.
7. A permission card appears: "Fake wants to edit hello.txt" (not "Claude wants to…"),
   with Allow and Deny (an "always" button shows only when the agent offers one).
8. Click Allow. The card turns into "Allowed: edit hello.txt", the tool row shows, and
   the turn ends with its footer.

## C. Trust is remembered

9. Settings → Permissions → Balanced, close Settings.
10. Open another "Fake agent" tab in the same folder. No trust card this time.
11. Send "make a file". No permission card; the chat says the edit was allowed
    automatically, and Settings → Permissions logs the decision.

## D. Refusing to trust

12. Settings → General → Default folder: a folder never trusted → Save. Open a "Fake
    agent" tab; the trust card names that folder. Click "No, don't start". The tab
    shows "Not started: this folder isn't trusted…" and a Restart button.
13. Click Restart. The trust card comes back.

## E. Terminal ↔ chat switch keeps tabs running (real Claude Code and Kiro)

Setup: `scripts/test-mode-switch-ui.sh` state (mode terminal, a trusted folder).

14. Open a Claude Code tab. The terminal shows Claude Code's own "Accessing workspace"
    trust menu (leave it unanswered).
15. Open a Kiro tab. The terminal shows Kiro's own "Trust this workspace?" menu (leave it).
16. Settings → General → Mode: Chat → Save. Settings closes.
17. Kiro tab: a chat view, no Restart button, no leftover menu card. Once the box
    says "Ask Kiro…" (Enter does nothing while it starts), send "Reply with
    just the word PONG." Kiro answers PONG.
18. Claude tab: a chat view, no Restart button, and Claude's terminal menu is gone (no
    card). Send the same message. Claude answers PONG.
19. Settings → Mode: Terminal → Save. Each tab shows its terminal again: the agent runs
    there again and shows its own trust menu (Claude's "Accessing workspace", Kiro's
    "Trust this workspace?"), and there is no Restart button.

## F. Closed agent sessions stay in Sessions history (stand-in agent)

Setup: `scripts/test-agents-ui.sh` state (mode chat, a "Fake agent" engine, a new folder).

20. Open a "Fake agent" tab. It opens selected, with its own trust card (the tab D left
    open shows one too, so check the new tab is the selected one before answering).
    Click "Yes, I trust this folder", type "make a file", press Enter and click Allow.
    The turn ends.
21. Close the tab with its ×. No tab is left.
22. Click Sessions in the title bar. The closed session is listed under Recent with a
    FAKE badge before its title, and a time ("just now"), not "Open".
23. Click that row. It opens again as a tab with the FAKE badge and its earlier chat.
