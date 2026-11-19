---
name: cs-spec-testing
description: Use for any test work in a Commonshell session (writing, running or fixing integration, end-to-end, UI, web or phone tests, or Selenium IDE .side files) and whenever there is a spec to verify (requirements, acceptance criteria, an issue or a PR description). Turns the spec into manual test cases, checks each step against the real target, then builds and runs the .side file and reports coverage.
metadata:
  managed-by: commonshell
  version: "1"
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
   writing the next one: a one-step (or few-step) .side file run with `cs test --side`,
   or reading the page (`curl`) for selectors. Record what you saw next to the step.
4. **Only then add the checked steps to the .side file.** One .side test per case; its name
   starts with the case ID (`LOGIN-1 wrong password shows an error`).
5. **Run the whole file**: `cs test --side <file> --no-visual --no-reflect` plus the target's
   flags (see `cs-web-testing`, `cs-appium-testing`). A coming
   `cs test --target microbrowser|headless|external|android|ios` will replace those flags
   once it lands; `cs test --help` shows what this build has.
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
