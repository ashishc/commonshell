# Skill: ui-change

Use for any UI change (Mac app or PWA).

## Steps

1. Add or refresh a Playwright visual test (`@visual`) for each changed
   screen; mask dynamic content (timestamps, CLI output, avatars); disable
   animations for screenshots.
2. Attach screenshots/video to the PR. Keep the visual set small (5–10 key
   screens); component-level where possible.
3. Check the Dec 5 bug classes explicitly: tab loads within budget and shows
   a clear error + retry on failure; figures match the known-good baseline;
   tab switching recovers after a dropped connection; settings persist across
   quit/relaunch; pairing flow still works.
4. Baselines update only via a reviewed PR (`npx playwright test
   --update-snapshots`) — never auto-update in CI.
5. Run `npx playwright test` and `bash scripts/check-sidefile-tests.sh`.
