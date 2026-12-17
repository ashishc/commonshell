# Procedures learned: compact by default, expandable on demand, never overflows

**Spec (user request, 2026-12-17):** "should PROCEDURES LEARNED be that tall it talkes most of the page in height ? can we give best UX experience to user"

Seen before the fix: on desktop, `Procedures learned` rendered all procedures (up to 12) fully expanded at once with multi-line commands, making the card several thousand pixels tall, stranding `What you asked for` above empty space, and pushing the rest of Settings → Knowledge off the page. Long unbroken commands could also overflow past the card edge.

- **S1:** `Procedures learned` starts compact on desktop and narrow screens: at most 4 rows are shown by default when more exist, and every row starts collapsed with a scannable title and 1-line `$ command` preview (card height stays compact, <= 360px on desktop).
- **S2:** Clicking a procedure row expands its unified before/after command diff (`−` failed command with error attached directly underneath, `+` working command with Copy button); clicking again collapses it.
- **S3:** When `verify` duplicates the final step, it shows "Same command verifies it." inline instead of repeating the full command; when `verify` differs, it shows a separate `Verify with` block.
- **S4:** Expanding a procedure with long unbroken worktree commands and multi-line scripts wraps cleanly inside the card with zero horizontal overflow at both desktop (1280px) and narrow (560px) widths.
- **S5:** Clicking `Show all 6` reveals all 6 procedures and switches to `Show fewer`; clicking `Collapse all` closes all open procedure rows.

Fixture (`npx vite` in `apps/desktop`): `/tests/harness/knowledge.html` (6 procedures, including a duplicate-verify item and a long multi-line worktree command).

| Case | Spec | Steps | Expected |
|---|---|---|---|
| PROC-1 | S1 | Open `/tests/harness/knowledge.html` at 1280×900. | `knowledge-procedures` renders 4 collapsed rows (`aria-expanded="false"`), zero `knowledge-procedure-details` open, height <= 360px, and a `Show all 6` button. |
| PROC-2 | S2, S3 | Click the first procedure (`Run the tests and get them passing.`). | Row expands (`aria-expanded="true"`), shows `knowledge-procedure-failed` with the error, the `+` working command with Copy button, and inline `Same command verifies it.` (no separate `knowledge-procedure-verify`). Clicking again collapses it. |
| PROC-3 | S2, S3, S4 | Click the second procedure (`Run the cs-memory tests in the agent worktree…`) at 1280×900 and again at 560×900. | Row expands with `knowledge-procedure-failed`, working command, and separate `knowledge-procedure-verify`; every element stays inside `knowledge-procedures` (`over <= 0`) and the page has no horizontal scroll (`scroll === 0`). |
| PROC-4 | S5 | Click `Show all 6`, expand row 6 (multi-step), click `Collapse all`, then click `Show fewer`. | All 6 rows appear and button reads `Show fewer`; row 6 shows step `2`; `Collapse all` closes open rows; `Show fewer` returns to 4 rows. |
