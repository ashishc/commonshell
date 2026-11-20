# Chat: tool calls in a row fold into one row

**Spec (user request, 2026-11-20):** "on commonshell UI these bash commands are distracting can change the UX a bit so that end user will not see so many rows without expanding"

- **S1:** Two or more tool calls in a row (with nothing said in between) show as one collapsed row that summarises them, e.g. "Ran 3 commands, read 1 file". Results in between don't split the row.
- **S2:** Expanding the row shows each call as before (its own row, with its command and output).
- **S3:** A single call between messages stays a single row, as today.
- **S4:** A failed call is not hidden: the collapsed row says how many failed.
- **S5:** While the agent works, the collapsed row shows the call that is running now (its command), so progress is visible without expanding.
- **S6 (user request, 2026-11-20: "all the Bash shells are in the line can you have steps count there?"):** The collapsed row shows how many steps it holds ("4 steps"), or, while one runs, which step it is on ("step 2 of 2"). Expanded, each call is numbered 1, 2, 3, ….

Same chat view on the desktop and the phone. Fixture: `npx vite` in apps/desktop (port 1420), phone harness `/tests/harness/phone.html?tools=1` (390x844). The fixture's turn: npm ci, npm test (fails), Read server/session.ts, npm test -- session, then text, then one Edit, then text. With `&live=1` the session is busy and a second run (git status done, npm run build running) follows.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| TG-1 | S1 | Open `?tools=1`. | One `tool-group` for the first four calls, reading "Ran 3 commands, read 1 file". No individual `tool-row` for them is visible. |
| TG-2 | S4 | Look at that group's row. | It says "1 failed" (`tool-group-failed`). |
| TG-3 | S3 | Look below the first reply. | The Edit call is a single `tool-row`, not a group. |
| TG-4 | S2 | Tap the group's row. | It opens and shows 4 `tool-row`s: npm ci, npm test, server/session.ts, npm test -- session. |
| TG-5 | S2 | Tap the npm test row inside. | It opens and shows "1 failing". |
| TG-6 | S5 | Open `?tools=1&live=1`. | The last group reads "Ran 2 commands", shows `npm run build` (`tool-group-live`) and a running dot. The first group shows no live call. |
| TG-7 | S6 | Open `?tools=1`. Look at the group's row, then tap it. | The row reads "4 steps" (`tool-group-steps`). Opened, its 4 rows are numbered 1, 2, 3, 4 (`tool-step`). The single Edit row has no number. |
| TG-8 | S6 | Open `?tools=1&live=1`. | The last group reads "step 2 of 2". The first group reads "4 steps". |
