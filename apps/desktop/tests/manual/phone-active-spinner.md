# Phone: working sessions show a spinner

**Spec (user request, 2026-11-22):** "On mobile pwa for active sessions show loading spinner".

- **S1:** In the phone's Sessions sheet, Active tab, a session that is working (or starting) shows a spinning loader in place of its status dot, labelled "Working" (or "Starting").
- **S2:** Active sessions that are ready or waiting keep their dot; History rows keep their clock.
- **S3:** The spinner stops spinning when the phone asks for reduced motion.
- **S4:** The desktop sidebar is unchanged (it keeps its dots).

| Case | Spec | Steps | Expected |
|---|---|---|---|
| SP-1 | S1 | Open `/tests/harness/phone.html?tools=1&live=1` at 390x844 (the session is working). Tap the session picker. | The "Fix the login bug" row in Active has `session-working`, spinning, labelled "Working". |
| SP-2 | S2 | Open `/tests/harness/phone.html` (the session is ready). Tap the session picker. | The Active row has no `session-working`; it shows its dot. |
| SP-3 | S2 | In SP-1, switch to History. | No row in History has `session-working`. |
| SP-4 | S3 | With reduced motion emulated, repeat SP-1. | The spinner's computed `animation-name` is `none`. |

## History count while it loads

**Spec (user request, 2026-11-23):** "The history shows 0 when sessions open first and then it shows 6 opened etc after some time which is wrong it should show loading spinner if history is being loaded."

- **S5:** Until the Mac answers `history`, the History tab shows a spinner in place of its count (never 0 or last time's count). The Active tab does the same until the open sessions are known.
- **S6:** While history loads and the phone has no copy, the History panel shows "Loading sessions…" with a spinner, not "No earlier sessions yet".
- **S7:** With a copy on the phone, its rows show at once while the tab's count spins.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| HL-1 | S5, S6 | Remove the phone's history copy (`cs.phone.history.*`), open `phone.html?historyDelay=never`, open the sheet, tap History. | `sessions-tab-history-loading` shows; the label has no number; `sessions-loading` shows; no "No earlier sessions yet". |
| HL-2 | S5 | Open `phone.html` (the Mac answers) and open the sheet. | The tabs read "Active · 1" and "History · 1"; no tab spinner. |
| HL-3 | S7 | After HL-2, open `phone.html?historyDelay=never`, open the sheet, tap History. | The tab spinner shows, h1 (`history-recent`) is listed, and there is no `sessions-loading`. |
