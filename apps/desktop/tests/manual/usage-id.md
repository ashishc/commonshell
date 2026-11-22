# Usage counts carry a random install ID

**Spec (user request, 2026-11-22):** "Install it on commonshell to emit the metrics for needed attributes": Analite's unique-users card (unique, new, active, churned users and day 1/7/30 retention) counts only hits that carry a `uid`, and neither Commonshell app sent one.

- **S1:** Every count the Mac app sends carries `uid`: a random ID made the first time it is needed, kept in the data folder (`telemetry/install-id`), 32 hex characters (it passes Analite's 8-64 `[A-Za-z0-9_-]` check). It is not made from anything about the machine, the person, an account or a team.
- **S2:** The same install sends the same ID on every send and across restarts; the CLI and the app share it (same data folder).
- **S3:** Switching counting off deletes the ID with the outbox; switching it on again makes a new one, so counts from before and after can't be linked.
- **S4:** The phone web app sends its own random ID (localStorage `cs.usage.id`), on real sites only (not localhost), never the Mac's.
- **S5:** About says so: every count carries the app version, the platform and a random install ID; "What we never count" no longer claims nothing links counts; "Where it goes" says the ID is random and reset by switching counting off.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| UID-1 | S1 | `cargo test -p cs-core telemetry` | A fresh data folder gets a 32-hex ID; a second call returns the same one. |
| UID-2 | S1, S2 | `cargo test -p commonshell send_tests` (desktop crate) with three events in the outbox. | Every hit in the batch has the same `uid`, equal to the install ID file. |
| UID-3 | S3 | Unit: set counting off, then on, and read the ID. | The file is gone after off; the ID after on differs from the first. |
| UID-4 | S4 | Phone web app unit: track two events on a non-local host and flush. | Both hits carry the same `uid`, stored under `cs.usage.id`. |
| UID-5 | S5 | Open Settings → About (`/` at 1280x1000 in the test app). | `about-counted` mentions "random install ID"; `about-never` doesn't say "links one count to another". |
