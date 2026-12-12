# Contributing to Commonshell

Commonshell is a local-first app that gives a UI to the user's own installed
Claude Code CLI, with a learning memory, agent tasks, and a plugin. It is
maintained part-time by one person. We want outside contributions — but only
high-quality ones land. This guide is the bar. Please read it before opening a PR.

## The bar in one paragraph

Discuss first, then write a small change, with a test file beside the code it
changes. CI must be green, the maintainer must approve, and one change means
one PR. If any link in that chain is missing, the PR will be closed or asked
to be split.

## Before you write code

- **Bug fix, docs, small refactor:** open a PR directly (link an Issue if one exists).
- **New feature, new plugin surface, behaviour change, breaking change:**
  open a Discussion first (Ideas category), then a one-page RFC. Do not open a
  feature PR without prior discussion — undiscussed feature PRs are usually
  closed immediately. A new feature is a long-term maintenance burden and
  needs maintainer agreement first.
- **Anything touching a long-term contract** — learning-memory format, plugin
  API, settings schema, CLI invocation — needs an RFC, no exceptions.
- **Questions and ideas belong in Discussions**, not Issues. Issues are for
  confirmed, actionable work only.

## The side-file test rule (this is the spec)

Every change ships with a **test file beside the code it changes**. No test
file, no merge. The test file is the spec: it states what the feature must do,
and CI runs it. `scripts/check-sidefile-tests.sh` enforces this on every PR —
if you changed a source file without a test file next to it, CI fails.

- Every bug fix needs a regression test (ideally failing before the fix).
- Every feature needs tests for the new behaviour.
- Do not set out to hit a coverage percentage; write tests that prove the
  behaviour. A flaky test gets fixed or deleted in the same PR, never skipped.

## One command for all checks

```sh
# from the repo root — install, then run every check CI runs
npm ci            # or the repo's install command; see README quickstart
npm run check     # lint + typecheck + unit + build (must all pass)
npx playwright test   # UI / E2E critical path
bash scripts/check-sidefile-tests.sh
```

The same checks run on GitHub Actions when your PR opens. Before raising a PR,
if e2e tests exist covering your change, run them locally and fix any failures.
Do not raise a PR with failing e2e tests; CI is confirmation, not first
discovery. Never merge on a lucky re-run — fix flakes at the root.

## Opening a PR

- Fork, branch `feat/…` or `fix/issue-123`, PR against `main`.
- One change per PR, ideally under ~400 lines changed. Large PRs will be
  asked to split.
- Fill in the PR template: linked issue/RFC, what changed, how tested
  (commands + results), screenshots/video for UI changes, docs updated,
  security notes.
- All PRs require 1 maintainer approval. Expect a first response within a
  week; ping once after 7 days. Review may take a few rounds.
- Do not merge your own PR. The maintainer merges.
- If you used AI to write the contribution, you are its author and you stand
  behind it, however it was written. No unreviewed bulk AI PRs.

## What the maintainer checks

Does it match the agreed RFC/issue? Does it touch a contract (memory schema,
plugin API, settings, CLI args) — and if so, is there a migration/compat
note? Are there tests for the new behaviour and a regression test for the bug?
Does the UI change have a screenshot/visual test? Are docs updated? Does it
add a dependency — if so, why, is its licence compatible with Apache 2.0,
and what does it cost in bundle size?

## Scope and non-goals

Commonshell is local-first and encrypted peer-to-peer by design. It does not
bundle or replace the Claude Code CLI, it does not host user data, and it does
not offer a hosted API. Proposals that contradict that design will be closed
as out of scope — that is a policy decision, not a personal rejection.

## Security and money code

Anything touching pairing, crypto, credentials, or payments gets extra
scrutiny and is tested by the maintainer personally on a real device. Report
vulnerabilities privately (see SECURITY.md) — never via a public issue.

## Good first issues

Labelled `good first issue` issues are genuinely small, well-specified, and
have a known-good approach, with pointers to the relevant files and the
command to run the relevant test. `help wanted` is the next rung up.
