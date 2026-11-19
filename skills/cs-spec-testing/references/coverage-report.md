# Coverage report

End every piece of test work with this table, built from the manual cases and the last run
of the whole .side file (not from earlier single-step checks).

```markdown
## Coverage: <feature>

Spec: <link> · File: tests/side/<feature>.side · Target: <URL or device> · Run: <date>

| Spec item | Case | Status | Notes |
|-----------|------|--------|-------|
| S1 Wrong password shows an error | LOGIN-1 | pass | |
| S2 Lock after 5 tries | LOGIN-2 | fail | App bug: form stays open after 5 tries (step 6, assertNotEditable id=email) |
| S3 Reset link expires after 1 h | — | not covered | Needs a clock the test can't move |
| S4 "Remember me" | LOGIN-3 | blocked | Spec doesn't say how long; asked |

Totals: 1 pass, 1 fail, 1 blocked, 1 not covered (4 spec items).
```

## Status values

- `pass`: every step of the case passed in the full run.
- `fail`: a step failed. Say whether it is an **app bug** (the app contradicts the spec)
  or a **test problem** still being fixed, and give the step and its error.
- `blocked`: the spec is unclear, or the target can't be reached; say what is needed.
- `not covered`: no case yet; say why.

Keep the rows in spec order, one row per (item, case) pair, so a reader can see at a
glance which items have no passing case.
