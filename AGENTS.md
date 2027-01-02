# AGENTS.md — Commonshell (agent instructions)

Read this before changing anything in this repo. CONTRIBUTING.md is the human
version; the two must agree. If they disagree, follow this file for commands
and flag the disagreement in your PR.

## Commands (repo root)

- Install: `npm ci` (or the install command in README quickstart)
- All checks: `npm run check` (lint + typecheck + unit + build)
- UI / E2E tests: `npx playwright test`
- Side-file gate: `bash scripts/check-sidefile-tests.sh`
- Rust/backend tests: `cargo test`

## Architecture boundaries

- Commonshell is a UI over the user's own installed Claude Code CLI. It does
  not bundle or replace the CLI. Never shell out to a bundled copy.
- State lives in: settings store, learning-memory store, plugin sandbox.
  Their file formats are versioned contracts — see `docs/architecture.md`.
- The app invokes the CLI with streaming output and cancellation; keep that
  contract intact.

## Rules

- Discuss first: no feature PR without a Discussion/RFC (see CONTRIBUTING.md).
- Every change ships with a test file beside the code it changes. No test
  file, no merge. Run `scripts/check-sidefile-tests.sh` before opening a PR.
- Never edit generated files. Never touch the memory schema without a
  migration + compat test (see `skills/memory-schema-change/`).
- Never touch pairing/crypto/credentials code without flagging it as
  security-sensitive in the PR.
- Test locally first, on the real app where possible, before calling a fix
  done. For UI changes, add/refresh a visual test + screenshot
  (see `skills/ui-change/`).
- Before raising a PR, if e2e tests exist covering your change, run them locally
  and fix any failures. Do not raise a PR with failing e2e tests; CI is
  confirmation, not first discovery. Never merge on a lucky re-run — fix flakes
  at the root.
- One change per PR. Small PRs only.
- Never commit secrets, tokens, or personal data. Never push directly to
  `main` — all changes go through a PR, and CI must be green.
- Skills for repeatable work live in `.claude/skills/` (adding-a-feature, ui-change,
  memory-schema-change). Follow them; do not improvise the workflow. (`skills/` is
  the skills the app ships to users; everything there is embedded by cs-core.)

## Existing repo rules (kept from the previous AGENTS.md / CLAUDE.md)

Pull requests only. Never commit or push directly to `main`: put every change on a branch, push it and open a pull request (`gh pr create`); it merges once CI passes. Run `scripts/install-git-hooks.sh` once per clone so git blocks commits and pushes to `main`; `.claude/settings.json` blocks them for Claude Code too.

Learning memory. Use the learnings recalled for this project, and search the memory graph for anything the task needs that they don't cover. Record each thing that worked, failed or was decided as soon as you know it (approach, outcome, why), not at the end: a session can close when it goes idle. Leave out `space` unless the user asked to share it with the team (team) or it must stay on this machine (private).
