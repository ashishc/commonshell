# Skill: adding-a-feature

Use for any new feature, plugin surface, behaviour change, or breaking change.

## Steps

1. Discussion first: open a Discussion (Ideas), then a one-page RFC —
   problem, who it helps, UX before/after, what it must NOT do, alternatives,
   risks (does it touch the Claude Code CLI, local files, or the memory store?).
   Do not write code until the maintainer agrees.
2. Branch `feat/<short-name>` off `main`. One change per PR.
3. Write the side-file test FIRST (it is the spec): a test file beside the
   code it will test, stating what the feature must do. Watch it fail.
4. Implement the smallest change that makes the test pass.
5. Run the full check set: `npm run check`, `npx playwright test`,
   `bash scripts/check-sidefile-tests.sh`, `cargo test` if backend changed.
6. Open the PR with the template filled in, linked RFC, and test results.
