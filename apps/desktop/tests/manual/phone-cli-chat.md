# Phone: Claude or Kiro started in a terminal shows as chat

**Spec (user request, 2026-11-20):** "On commonshell add chat mode support if user opens kiro or claude in the cli from phone user should see it in chat mode"

- **S1:** A shell tab where the person starts `claude` or `kiro-cli chat` by hand (from the phone's terminal or the Mac's) offers Chat on the phone, showing that agent's conversation. Without an agent it has Terminal and Files only.
- **S2:** When the agent starts in the shell the phone is showing, the phone switches to Chat. Later updates of the conversation don't pull the person back to Chat if they chose Terminal.
- **S3:** The chat names the agent (Claude or Kiro), and what the person sends from it is typed into that terminal.
- **S4:** When the agent quits, Chat goes away and the terminal shows.
- **S5:** Kiro tabs in terminal mode read Kiro's own saved chat (not only Claude's transcripts), so their Chat view isn't empty. (Rust: `cli::tests`, `tests::where_each_kind_of_tab_keeps_its_conversation`.)
- **S6:** On the Mac, the agent is seen within about 1.5 s, its conversation file found (Claude: `projects/<folder>/<id>.jsonl`; Kiro: `~/.kiro/sessions/*/<id>/`), and the phone told when it grows. (Rust: `crates/cs-session/tests/cli_in_shell.rs`, with stand-in agents in a real shell.)

Fixture: `npx vite` in apps/desktop on 127.0.0.1, phone harness `/tests/harness/phone.html?shell=1` at 390x844, which adds the shell tab `sh1`. Make `sh1` the open session: set localStorage `cs.phone.active` to `sh1` (and `cs.phone.view` as the case says), then reload. `fake.startAgent(id, engine, items)` / `fake.stopAgent(id)` stand in for the Mac seeing the agent start and quit; `fake.sent` records what the phone sent.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| CLI-1 | S1 | Open `sh1` with the view saved as `chat`. | Only Terminal and Files (`phone-view-terminal`, `phone-view-files`), no `phone-view-chat`. The terminal shows. |
| CLI-2 | S1, S2 | `fake.startAgent("sh1", "claude", [user "fix the build", text "Fixed it."])`. | `phone-view-chat` appears and is selected (`aria-checked=true`). The chat shows "fix the build" and "Fixed it.". |
| CLI-3 | S3 | Look at the composer. | Its placeholder is "Ask Claude…". |
| CLI-4 | S3 | Type "run the tests" in `chat-input`, press Enter. | `fake.sent` has `{id: "sh1", text: "run the tests"}`. |
| CLI-5 | S2 | Tap Terminal, then the conversation grows (`chat_reset` for `sh1`). | The terminal stays shown. |
| CLI-6 | S4 | `fake.stopAgent("sh1")`. | No `phone-view-chat`; the terminal shows. |
| CLI-7 | S1, S3 | `fake.startAgent("sh1", "kiro", [user "make notes.md"])`. | Chat is selected, shows "make notes.md", placeholder "Ask Kiro…". |
| CLI-8 | S2 | With nothing saved but the view (`terminal`), open the phone while Claude already runs in `sh1` (`?shell=1&agent=claude`). Then tap Chat. | Chat is offered but the terminal stays shown: the list loading doesn't count as the agent starting. Chat shows "already running". (An agent that started while the phone was closed, so the phone's saved list didn't have it, does switch to Chat when the phone opens.) |
