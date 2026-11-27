# Usage counts are always on

**Spec (user request, 2026-11-22):** "Keep the telemetry enabled by default don't off it" and "Don't give option to user to off it". Later: "On pwa make the same change on Android app also".

- **S1:** The Mac app counts always. There is no switch. A `telemetry.json` saying `{"enabled":false}`, left by the old switch, is ignored.
- **S2:** Settings → General → Privacy says "Anonymous usage counts" and "Always on", with no switch.
- **S3:** About doesn't say how to stop counting. It says counting is always on.
- **S4:** The phone web app counts always (it never had a switch). The Android and iPhone apps count the same events, with platform `android` or `ios`. They send nothing from a dev build (a Vite URL with a port).

Fixture: `scripts/test-telemetry-ui.sh`. It runs the bridge in a temp home that already holds `telemetry.json {"enabled":false}`. Counted panels are in `$home/telemetry/outbox.jsonl`.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| TA-1 | S1 | Start the bridge in a home whose `telemetry.json` is `{"enabled":false}`. Open the app, then Settings. | The outbox holds `panel_viewed` `settings`. |
| TA-2 | S2 | Look at Settings → General → Privacy. | `telemetry-note` reads "Always on"; there is no `telemetry-switch`. |
| TA-3 | S3 | Open Settings → About. | `about-counted` and `about-never` are shown. The page doesn't contain "To stop counting", and it contains "Counting is always on". |
| TA-4 | S1 | Open the Team tab. | The outbox ends with `panel_viewed` `team`. |
| TA-5 | S1 | `cargo test -p cs-core telemetry`. | `counting_is_always_on_even_where_it_was_switched_off_before` passes. |
| TA-6 | S4 | Read `pwa/track.ts`: set the surface to `android`, then call `track` on `tauri.localhost` (no port), and again on `127.0.0.1:1420`. | The first call queues a hit with `pf=android`. The second queues nothing. |
