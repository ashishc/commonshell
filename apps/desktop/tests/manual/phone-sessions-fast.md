# Phone: open sessions show at once

**Spec (user request, 2026-11-22):** "On commonshell via pwa I can't see currently open sessions can you make it faster".

Cause: the phone's Sessions sheet built its Active list from the Mac's `history` call. That call reads every past conversation, so the sheet showed "Loading…" until it answered. When the link was down it showed "Nothing is open on your Mac", because a failed call became an empty list that was never reloaded. Meanwhile the phone already had the open sessions (`list`, kept on the phone).

- **S1:** The Active tab lists the open sessions the phone already has, as soon as the sheet opens, whether or not `history` has answered.
- **S2:** When `history` answers, its first prompt and time fill in on the open rows.
- **S3:** If `history` fails (the link is down), the open sessions still show. History shows what it showed last time, from the phone's own copy.
- **S4:** History opens with the list from last time and updates when `history` answers.

Fixture: `npx vite` in apps/desktop (port 1420), `/tests/harness/phone.html` at 390x844.
- `?historyDelay=ms` makes `history` answer late; `?historyDelay=never` makes it never answer.
- `fake.historyFails = true` makes it fail.
- The fake Mac has one open session, s1 "Fix the login bug". Its history also has a closed session, h1 "Old refactor".

| Case | Spec | Steps | Expected |
|---|---|---|---|
| PS-1 | S1 | Open the page with `?historyDelay=never` and tap the session title (`phone-session-picker`). | The Active tab lists s1 (`history-open`) with no "Loading…" text. |
| PS-2 | S2 | Open the page (history answers in 50 ms) and open the sheet. | The s1 row shows its first prompt, "Make login work". |
| PS-3 | S3 | Set `fake.historyFails = true`, then open the sheet. | s1 is listed; "Nothing is open on your Mac" isn't shown. |
| PS-4 | S4 | Open the page normally and open the sheet's History tab: h1 shows. Reload with `?historyDelay=never` and open History. | h1 shows straight away from the phone's copy, with no "Loading…" text. |

## The Mac app: past sessions show at once

**Spec (user request, 2026-11-22):** "On commonshell the sessions take some time to come up use cache to make it appear super fast."

- **S5:** The sidebar's past sessions, the ⌘O Sessions list and the welcome screen's recent sessions show the list from last time straight away. When the Mac's `history` answers, the fresh list replaces it. If `history` fails, the list stays as it was.

Fixture: `/tests/harness/knowledge.html?show=sidebar` at 1100x700. `&historyDelay=never` makes `history` never answer.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| PS-5 | S5 | Open the sidebar harness normally: the past sessions (`sidebar-past-row`) show. Reload with `&historyDelay=never`. | The same past sessions show straight away, with no "Loading…" text in `sidebar-past`. |
