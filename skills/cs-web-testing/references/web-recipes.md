# Web testing recipes

## Check one step on its own

Write the step (and the few steps that lead up to it) into a scratch file outside the test
folder and run it against the same target the real file will use:

```sh
cat > /tmp/step.side <<'EOF'
{"version": "2.0", "name": "step", "url": "http://127.0.0.1:5173",
 "tests": [{"name": "LOGIN-1 step 3", "commands": [
   {"command": "open", "target": "/login", "value": ""},
   {"command": "type", "target": "id=password", "value": "wrong${KEY_ENTER}"},
   {"command": "waitForElementVisible", "target": "css=.error", "value": "15000"},
   {"command": "verifyText", "target": "css=.error", "value": "?"}
 ]}]}
EOF
cs test --side /tmp/step.side --target microbrowser --no-visual --no-reflect
```

In the microbrowser the page stays where the step left it, so the next check can start
from there without `open`.

To read the page's real text before writing an `assertText`, end the scratch run with a
`verifyText` (or `verifyValue`) expecting `?`: it fails softly and its error shows the
actual text (`text of css=.error is "Wrong email or password", expected "?"`). Copy that
into the real step. `cs test` doesn't print `echo` output; it's only in the run record.

## What a run reports

Each test prints pass or fail, every step with its time or its error, console errors,
failed requests (HTTP 4xx/5xx; a missing favicon is ignored), and the screenshots folder:
one shot of the first failing step and one at the end, under
`~/.commonshell/screenshots/<run id>/`. The exit code is 1 when any test failed.
A passing run can still show console errors: read them before calling the case a pass.

## Flags worth knowing

- `--no-visual`: skip the Claude screenshot check (use it for .side runs you check yourself).
- `--no-reflect`: skip the learning step after the run.
- `--test "<name>"`: run one test from the file.
- A URL before the flags overrides the file's base `url`:
  `cs test http://127.0.0.1:4000 --side f.side` runs the same file against another server.
- `cs test <url> "<what to verify>"` asks Commonshell to write a test itself. Don't use it
  for spec-based work: it skips the manual cases.

## Page state between tests

All tests in one file run in order in one browser session: cookies, storage and the
current page carry over. Start each case with `open` to a known page, and sign in (or out)
in the case that needs it. To reset storage, run a script:

```json
{"command": "executeScript", "target": "localStorage.clear(); sessionStorage.clear();", "value": ""}
```

## Things the runner doesn't do

- No frame or window switching (`selectFrame`, `selectWindow`): test the framed page on its
  own URL, or read it with `executeScript`.
- No `assertAttribute`: use `storeAttribute` (`locator@attr`) then `assert`, or an
  `executeScript` that returns a string, then `assert <var> <expected>`.
- `open` resolves `/path` against the base URL's origin, a bare `path` against the whole
  base URL, and keeps `http(s)://`, `about:` and `data:` URLs as they are.

## Responsive layouts

`setWindowSize` takes `WIDTHxHEIGHT` in the target (`900x700`). For phones use `--mobile`
(390×844, touch, mobile user agent) rather than a small desktop window, or a real phone
through `cs-appium-testing`.
