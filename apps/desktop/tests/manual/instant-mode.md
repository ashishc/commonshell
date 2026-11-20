# Settings: Terminal ↔ Chat applies at once, no Save

**Spec (user request, 2026-11-20):** "On commonshell apply changes for switch between cli to chat without needed to click on save button"

- **S1:** Picking Terminal or Chat under Settings → General → Sessions saves and applies at once. No Save button comes up for it.
- **S2:** Open agent tabs restart in the new mode right away (the "Restarting open sessions in the new mode…" banner shows while they do), and their conversations carry over, as Save did before.
- **S3:** Other settings still wait for Save. Picking a mode saves only the mode, never another change you haven't saved, and leaves that change pending.
- **S4:** Under the choice, a line says it switches at once and what happens to open tabs.
- **S5:** The same on the phone (Apps → Settings), where the Mac keeps the choice.

Fixture: the test bridge with the stand-in agent (`SERVE=1 sh scripts/test-agents-ui.sh`), which starts in chat mode. Real tabs restarting (S2) are checked with the real Claude and Kiro in scripts/test-mode-switch-ui.sh (`test-all.sh --with-agents`).

| Case | Spec | Steps | Expected |
|---|---|---|---|
| MS-1 | S1, S4 | Open Settings (⌘,). | Chat is selected. The line "Switches at once: open tabs restart in the new mode, and their conversations carry over." is under the choice. No Save button. |
| MS-2 | S1 | Click Terminal. | Terminal is selected. No Save button appears. |
| MS-3 | S1 | Reload the page and open Settings. | Terminal is still selected: it was saved. |
| MS-4 | S3 | Turn "Name sessions automatically" on (don't save), then click Chat. | Chat is selected. Save is still there, for the other change. |
| MS-5 | S3 | Reload and open Settings. | Chat is selected (saved). "Name sessions automatically" is back to off (that change wasn't saved). |
| MS-6 | S2 | (Real agents) Open a Claude and a Kiro tab in terminal mode, then pick Chat in Settings. | Without Save, the banner shows, then each tab is in chat with its conversation; picking Terminal brings them back. |
