# Manual test case template

One markdown file per feature: `tests/manual/<feature>.md` (or the project's own folder).
Copy this, then fill it in from the spec before writing any .side file.

```markdown
# <Feature> — manual test cases

Spec: <link or path to the requirements, issue or PR>
Target: <URL, app id or device> · Run with: <cs test flags>

## Spec items

| ID | Item (quoted or paraphrased from the spec) |
|----|--------------------------------------------|
| S1 | A wrong password shows "Wrong email or password" and keeps the email. |
| S2 | After 5 wrong tries the form is locked for 60 seconds. |

## Cases

### LOGIN-1 Wrong password shows an error
Covers: S1
Preconditions: signed out; account demo@example.com exists.

| # | Step | Expected | Checked |
|---|------|----------|---------|
| 1 | Open /login | The sign-in form shows (`css=form#login`) | ok |
| 2 | Type demo@example.com into `id=email` | The field holds the address | ok |
| 3 | Type `wrong` into `id=password`, press Enter | `css=.error` reads "Wrong email or password" | ok |
| 4 | — | `id=email` still holds demo@example.com | ok |

Status: pass

### LOGIN-2 Five wrong tries lock the form
Covers: S2
...
```

## Rules

- **IDs:** `<FEATURE>-<n>`, upper case, never reused. A case that is dropped keeps its ID,
  marked `removed`.
- **Covers:** every case names at least one spec item; every spec item has at least one case
  or is listed as not covered, with the reason.
- **One action per step**, with an observable expected result: text, a value, an element
  present or gone, a title, a URL. "Works" is not an expected result.
- **Checked:** fill it in while running each step on its own: `ok`, or what actually
  happened. Only `ok` steps go into the .side file.
- **Negative and edge cases** come from the spec too: limits, empty input, errors it names.

## From case to .side test

Each case becomes one test in the .side file, named `<ID> <title>`:

```json
{
  "name": "LOGIN-1 Wrong password shows an error",
  "commands": [
    {"command": "open", "target": "/login", "value": ""},
    {"command": "waitForElementVisible", "target": "css=form#login", "value": "15000"},
    {"command": "type", "target": "id=email", "value": "demo@example.com"},
    {"command": "type", "target": "id=password", "value": "wrong${KEY_ENTER}"},
    {"command": "assertText", "target": "css=.error", "value": "Wrong email or password"},
    {"command": "assertValue", "target": "id=email", "value": "demo@example.com"}
  ]
}
```

Run one case with `cs test --side <file> --test "LOGIN-1 Wrong password shows an error"`.
Tests in one file run in order in the same browser or app session, so a case that needs a
clean start opens its own page (or deep link) first.
