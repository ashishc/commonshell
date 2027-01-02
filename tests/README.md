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
| `remote` (`external` is the old name) | A tab of Chrome on any computer, paired with Commonshell through the Commonshell Browser Link extension (`apps/browser-extension`, protocol in its `PROTOCOL.md`) over an end-to-end encrypted peer-to-peer link. The person there clicks Allow (`cs test` waits 120 s, `COMMONSHELL_REMOTE_TIMEOUT_SECS` or `test.remote_timeout_secs`); `--browser <name>` picks one when several are paired. Needs the Commonshell app running. Desktop web commands only: swipes, `hideKeyboard` and window switching fail clearly. Automated by `scripts/test-remote.sh` (a stand-in Mac and a throwaway Chrome; needs the internet; manual cases in `apps/browser-extension/tests/manual-remote.md`). |

## Writing a test: manual cases first

Don't write a whole `.side` file in one go.

1. Write the cases as a numbered list in a markdown file next to the tests
   (`apps/desktop/tests/manual/<feature>.md`): what to do and what you should see.
2. Run each step on its own against the real thing (`cs exec-step <command> [target] [value]`
   runs one command in the microbrowser, `cs exec-test` runs several in order, `cs exec-js` reads the page, `cs test --side <file>
   --test <name> --steps <n>` reruns step n of a test, or check it by hand) and check that it does what the case says. Check that a check can
   fail, too: break the condition once and see it fail.
3. Then add the steps to the `.side` file, and a runner (or a line in
   `scripts/test-all.sh`) so the suite runs it.

To start a harness test from empty storage, open the page, run
`localStorage.clear(); Storage.prototype.setItem = () => {};` in one `executeScript`,
then open the page again. A bare `localStorage.clear()` is not enough: the page's own
effects (a lazily mounted panel saving its settings) can write the last test's state
back after the clear, which made `files-touched` FT-5 search file contents on slow CI.

## Known gaps

- Nothing in the suite is marked known-failing. `scripts/test-all.sh` still has a
  `known_failing` list for a harness page that fails for a reason outside the suite.
- Only with `--with-network`, and not run in a loopback-only check: `team` (`cs team
  listen`, invites, joins and sync open a peer-to-peer endpoint on all interfaces) and
  `pwa-pairing` (the stand-in Mac needs the internet for its relay). The Team panel's
  loopback parts (start screens, create, library, backup, leave, and the phone's Team
  screen) run by default in `team-panel` (`scripts/test-team-panel-ui.sh`).
- The website's `site-*.side` files run in `site` (`scripts/test-site-ui.sh`, `site/` served
  as static files), except `site-download.side` (the download page isn't in `site/`).
- Not in the suite: `pwa-memory-diag.side` (needs a stand-in Mac that isn't in this repo), `long-chat.side`
  (needs a long transcript seeded), `apps/desktop/tests/sessions.side` (real Claude Code; no
  runner yet), `ui.side` (run by `cargo test -p cs-cli --test ui_e2e`).
- The overflow checks `font-size-overflow` and `phone-chat-overflow` keep a fixed pause
  before they measure. `phone-font-overflow` waits for each screen's last-loaded element
  instead; its harness column (`knowledge.html?show=phoneapp&width=`) is also the box for
  fixed sheets, so a sheet is measured at the phone's width, not the wider window's.

## Publishing the test library

The repository is under the Apache License 2.0 (`LICENSE`). Before publishing it or any part of it, run
`scripts/check-public.sh`: it fails on a real home folder (fixtures use `/Users/me` or
`/Users/sam`), an old product name, or a private key or token in a tracked file.
`tests/experiments/` holds one-off explorations against live sites (Commonshell's own
phone app, its analytics dashboard, developer.apple.com); they hold no secrets, but they
are not tests and are left out of the suite.
