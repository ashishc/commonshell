# Usage counts are opt-in

**Spec (open-source preparation, 2026-12-03):** nothing about usage is recorded or sent until the person turns it on, and no script from another site runs on the page that holds the phone's private key. This replaces the 2026-11-22 "always on, no switch" decision.

- **S1:** The Mac app and `cs` record and send nothing, and make no install ID, unless `telemetry.json` in the data folder says `{"opted_in":true}`. What the old on-by-default switch saved (`{"enabled":…}`) is not an opt-in.
- **S2:** Settings → General → Privacy has a switch, "Share anonymous usage counts", off by default. Turning it off deletes the install ID and whatever is waiting.
- **S3:** About says nothing is counted unless it is turned on, and lists what would be.
- **S4:** The phone web app and the Android and iPhone apps have the same switch in their Settings (`cs.usage.on` in localStorage). Off: nothing queued or sent, and no `cs.usage.id`.
- **S5:** The phone web app's page loads scripts only from its own site, and its Content-Security-Policy refuses any other.

Fixtures: `scripts/test-telemetry-ui.sh` runs the bridge in a temp home whose `telemetry.json` is `{"enabled":true}`. `apps/desktop/scripts/check-pwa-network.mjs` checks the built phone page.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| TO-1 | S1 | Start the bridge in a home whose `telemetry.json` is `{"enabled":true}`. Open the app, then Settings. | There is no `$home/telemetry` folder. |
| TO-2 | S2 | Look at Settings → General → Privacy. | `telemetry-switch` has `aria-checked="false"`. |
| TO-3 | S3 | Open Settings → About. | `about-counted` and `about-never` are shown. The page says "Usage counts are off until you turn them on" and doesn't say "always on". |
| TO-4 | S2 | Turn the switch on, then open the Team tab. | `aria-checked="true"`; the outbox holds `panel_viewed` `team`. |
| TO-5 | S2 | Turn the switch off again. | `aria-checked="false"`; the outbox and the install ID are gone. |
| TO-6 | S1 | `cargo test -p cs-core telemetry` and `cargo test -p cs-desktop send_tests`. | `nothing_is_counted_until_the_person_turns_it_on`, `turning_it_off_forgets_the_id_and_what_was_waiting` and `nothing_is_sent_and_no_id_is_made_while_usage_counts_are_off` pass. |
| TO-7 | S4, S5 | After `npm run pwa:build`, `node apps/desktop/scripts/check-pwa-network.mjs`. It opens the built page in Chrome as `app.commonshell.com` and waits 8 s. Then it sets `cs.usage.on` and reloads. | Off: every request goes to the page's own site, and there is no `cs.usage.id`. On: one batch goes to the collector. An injected remote script is refused by the policy. |
