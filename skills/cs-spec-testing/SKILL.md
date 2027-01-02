---
name: cs-spec-testing
description: Use for any test work in a Commonshell session (writing, running or fixing integration, end-to-end, UI, web or phone tests, or Selenium IDE .side files) and whenever there is a spec to verify (requirements, acceptance criteria, an issue or a PR description). Turns the spec into manual test cases, checks each step against the real target, then builds and runs the .side file and reports coverage.
metadata:
  managed-by: commonshell
  version: "3"
---

# Spec-based testing

**The rule: never write a whole .side file in one go.** Tests come from the spec, and every
step is proven on the real target before it goes into the file.

## Workflow

1. **Find the spec.** Requirements, acceptance criteria, an issue, a PR description or the
   person's message. Number its items (`S1`, `S2`, ...) if they aren't numbered. If there is
   no spec, write the items you are testing against and confirm them with the person.
2. **Write manual test cases** in markdown, one file per feature. Every case has an ID
   (`<FEATURE>-<n>`, e.g. `LOGIN-1`) and names the spec item(s) it covers. Each step is one
   action with its expected result. Template: [references/case-template.md](references/case-template.md).
3. **Run each manual step on its own** against the target, and check the result before
   writing the next one. In the microbrowser, run the step's command by itself on the page
   as it is: `cs exec-step click id=go` (MCP: `exec_step`), and read the page to pick
   locators or check a result with `cs exec-js "document.querySelector('#msg').textContent"`
   (MCP: `exec_js`). Fix and rerun the command until it does what the case says, record what
   you saw next to the step. When every step of the case works, run them together on the
   page they start from: `cs exec-test '[{"command":"open","target":"/"}, ...]'` (MCP:
   `exec_test`), then add the commands to the case's .side test.

   Read the screen as text, not as an image: `cs page` (every heading, notice and element
   one can act on, one line each, ending in a locator that finds only it), `cs page find
   "sign in"` (just the few best matches) and, after a step, `cs page --changes` (only the
   lines added and removed). `--target android` reads the Android app on screen the same way.
   Take a screenshot only when how it looks is what you are checking.

   Over MCP the whole loop is: `page_find` or `page_snapshot` (lines with ready locators;
   `changes: true` after a step) → `exec_step` until the step works → `side_add_step` (runs it again
   and writes it only if it worked; starts the file with `url`) → next step. Use `side_read`
   to see the numbered steps, `side_update_step` / `side_remove_step` to change one, and
   `exec_test` or `run_web_test` with `steps` to rerun them. To rerun a
   step already in the file: `cs test --side <file> --test "<case>" --steps <n>` (on a
   fresh browser the earlier steps run first as setup).
4. **Keep only checked steps in the .side file.** One .side test per case; its name
   starts with the case ID (`LOGIN-1 wrong password shows an error`).
5. **Run the whole file**: `cs test --side <file> --target <target> --no-visual --no-reflect`,
   with `microbrowser`, `headless` (the default), `android` or `ios` (see `cs-web-testing`,
   `cs-appium-testing`).
6. **Report a coverage table**: spec item, case, status (pass, fail, blocked, not covered).
   Format: [references/coverage-report.md](references/coverage-report.md).

## When a step fails

Decide whether the app or the test is wrong, **using the spec as the referee**:

- The app does what the spec says, the step expected something else: fix the test
  (selector, timing, wrong expectation) and run that step again.
- The app contradicts the spec: it's a bug. Keep the failing step, mark the case `fail`,
  and report it with the spec item, the expected and actual result and the step's error.
- The spec is silent or ambiguous: don't guess. Mark the case `blocked` and ask.

Never weaken an assertion just to make a run green.

## Where files go

Use the project's existing test folders if it has them (for example `tests/commonshell/`).
Otherwise:

- `tests/manual/<feature>.md`: the manual cases, with the results of the step checks.
- `tests/side/<feature>.side`: the automated version, one test per case.

## Related skills

- `cs-web-testing`: web apps in the Commonshell microbrowser or headless.
- `cs-selenium-testing`: the .side format, every command and locator, WebDriver browsers.
- `cs-appium-testing`: Android and iOS apps and mobile web through Appium.
