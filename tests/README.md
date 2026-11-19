# Tests

Commonshell has two kinds of tests. Rust unit and integration tests run with `cargo test`.
Browser tests are Selenium IDE `.side` files, run by Commonshell's own runner
(`cs test --side <file>`, crates/cs-core/src/webtest). This file covers the browser tests.

## Layout

| Where | What |
|---|---|
| `apps/desktop/tests/*.side` | The desktop app's real UI, served by the test bridge (below). Each has a runner in `scripts/`. |
| `apps/desktop/tests/manual/*.md` | Manual test cases, written before the `.side` files that automate them. |
| `apps/desktop/tests/harness/*.html` | Pages that render one part of the app (phone, pairing, setup, knowledge, team) with its Mac calls faked, served by the Vite dev server. |
| `apps/desktop/tests/fixtures/` | Small sites the tests open (for example `mb-site` for the microbrowser). |
| `tests/commonshell/*.side` | Mostly harness-page tests (phone layout, text sizes, files, projects), plus the phone web app (`pwa*.side`) and a cross-origin form (`iframe-field-check.side`, fixture in `fixtures/iframe-login`). |
| `crates/cs-core/tests/side/`, `crates/cs-core/tests/manual/` | Appium tests for iOS and Android, and their manual cases. |
| `crates/cs-cli/tests/ui_e2e.rs` | Runs `apps/desktop/tests/ui.side` against `cs serve`. |
| `tests/experiments/` | One-off explorations against live sites. Not tests: never run by the suite. |

The **test bridge** (`crates/cs-session/examples/bridge.rs`) serves the built desktop UI
(`apps/desktop/dist`) on `127.0.0.1:<port>`, with the real session backend behind a
stand-in for Tauri's IPC. It has a data folder of its own, so it never takes the running
app's live socket or browser.

## Running

Everything, built once and run in parallel, with a summary table:

```
scripts/test-all.sh               # bridge suites and harness pages, headless
scripts/test-all.sh -j 8          # 8 suites at a time (default 6)
scripts/test-all.sh --only phone  # suites whose name contains "phone"
scripts/test-all.sh --with-agents # also real Claude Code and Kiro (uses a little quota)
scripts/test-all.sh --with-network  # also suites that need the internet or open a
                                    # peer-to-peer endpoint on all interfaces (team, pwa)
scripts/test-all.sh --android --ios # also Appium; skipped without Appium or a device
```

One suite: `scripts/test-<name>-ui.sh` (and `test-stale-build.sh`, `test-pwa-update.sh`,
`test-pwa.sh`, `test-appium-*.sh`). Each builds what it needs unless `CS_PREBUILT=1`.

One harness page: start Vite (`cd apps/desktop && npx vite`) and run
`cs test http://127.0.0.1:1420 --side tests/commonshell/<file>.side`.

Rules every script follows (shared code in `scripts/lib.sh`):

- **Its own data folder.** `COMMONSHELL_HOME` is a temp folder for `cs test` and for each
  bridge, so a run never touches your Commonshell, its live socket or its microbrowser.
  Do the same when you run `cs test` by hand: `COMMONSHELL_HOME=$(mktemp -d) cs test ...`.
- **Free ports on 127.0.0.1.** Every server binds to 127.0.0.1 on a free port (or the one
  in its environment variable, named in the script's header).
- **No fixed sleeps.** Wait for something on the page (`waitForElementPresent`, a mark the
  bridge sets such as `html[data-update-checks]`) or poll for a file or URL.
- **Exit 77 means skipped** (a missing device, agent or tool).

## Where a test runs: `--target`

`cs test --target <target>` (and `target` in the MCP tool `run_web_test`):

| Target | Runs in |
|---|---|
| `headless` | A fresh headless Chrome (the default). `--headed` shows it; `--mobile` emulates a phone. |
| `microbrowser` | The Commonshell app's microbrowser, where the person can watch. Same as the old `--shared-browser`. Automated runs use `headless`: the microbrowser is the person's. |
| `android`, `ios` | A phone or simulator through Appium (`--appium <url>`, default `http://127.0.0.1:4723`), with `--device` and `--app`. Same as the old `--appium <url> --platform android\|ios`. |
| `external` | The person's own browser, through the Commonshell browser extension. Not available yet: it gives a clear error. |

## Writing a test: manual cases first

Don't write a whole `.side` file in one go.

1. Write the cases as a numbered list in a markdown file next to the tests
   (`apps/desktop/tests/manual/<feature>.md`): what to do and what you should see.
2. Run each step on its own against the real thing (a scratch `.side` file with the steps
   so far, or by hand) and check that it does what the case says. Check that a check can
   fail, too: break the condition once and see it fail.
3. Then add the steps to the `.side` file, and a runner (or a line in
   `scripts/test-all.sh`) so the suite runs it.

## Known gaps

- `phone-font-overflow.side` finds real overflow at 360 px and 150% text (knowledge
  filters, sheets, settings tabs): an app fix, or new expectations, is needed.
- `phone-browser-typing.side` uses `view=browser` in the phone harness, which the harness
  no longer has since the phone layout changed.
- `team-panel.side` tests the old cloud team id and token, which are gone from the app.
- Not in the suite: `site-download.side` (the website isn't in this repo), `long-chat.side`
  (needs a long transcript seeded), `apps/desktop/tests/sessions.side` (real Claude Code; no
  runner yet), `ui.side` (run by `cargo test -p cs-cli --test ui_e2e`).
- The overflow checks (`font-size-overflow`, `phone-chat-overflow`, `phone-font-overflow`)
  keep a fixed pause before they measure. A "page has settled" wait (fonts loaded, no DOM
  change for 300 ms, animations done) was tried instead and measured too early: the
  sheet overflows that `phone-font-overflow` finds after the pause went unseen. A mark
  from the harness when a screen has finished loading would let them wait instead.
- `mode-switch.side` still has fixed pauses while a real agent's terminal starts; they can
  only be replaced with a real agent to check against.

## Publishing the test library

The repository is MIT-licensed (`LICENSE`). Before publishing it or any part of it, run
`scripts/check-public.sh`: it fails on a real home folder (fixtures use `/Users/me` or
`/Users/sam`), an old product name, or a private key or token in a tracked file.
`tests/experiments/` holds one-off explorations against live sites (Commonshell's own
phone app, its analytics dashboard, developer.apple.com); they hold no secrets, but they
are not tests and are left out of the suite.
