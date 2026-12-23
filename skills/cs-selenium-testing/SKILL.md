---
name: cs-selenium-testing
description: Use when writing, reading or fixing Selenium IDE .side files for Commonshell's runner (cs test --side), when choosing a command or locator for a step, or when running .side tests in a WebDriver browser (headless or headed Chrome, mobile emulation, Safari, Firefox or a Selenium Grid).
metadata:
  managed-by: commonshell
  version: "4"
---

# Selenium IDE .side files in Commonshell

Build the file case by case as `cs-spec-testing` says; never write it in one go.

## Format

JSON, Selenium IDE format version 2.0:

```json
{
  "version": "2.0",
  "name": "Login",
  "url": "http://127.0.0.1:5173",
  "tests": [
    {"name": "LOGIN-1 Wrong password shows an error", "commands": [
      {"command": "open", "target": "/login", "value": ""},
      {"command": "assertTitle", "target": "Sign in", "value": ""},
      {"command": "assertText", "target": "css=h1", "value": "Sign in"}
    ]}
  ]
}
```

- `url` is the base: `open /path` resolves against its origin.
- Each command has `command`, `target`, `value`; optional `comment`, and `targets`
  (alternative locators `[["css=#a", "css:finder"], ...]`, tried in turn). `id`s are optional.
- Tests run in file order, in one session; `suites` are read but don't change that.
- A command starting with `//` (or empty) is skipped, so `"//click"` comments a step out.
- `${name}` in a target or value is a stored variable; `${KEY_ENTER}`, `${KEY_TAB}` etc.
  are keys in `type`/`sendKeys`.

## The assert rule

Element checks take the **locator in target** and the **expected value in value**
(`assertText css=h1 / Sign in`). Exceptions: `assertTitle`/`verifyTitle` take the expected
title **in target**; `assert`/`verify` take a **variable name** in target and the expected
value in value. `assert*` stops the test on failure; `verify*` records it and goes on.
Text comparisons are exact after collapsing whitespace.

Every command, with its target and value: [references/commands.md](references/commands.md).
Every locator: [references/locators.md](references/locators.md). Anything else
(`assertAttribute`, `selectFrame`, `if`/`while`, `run` ...) is not supported and fails its step.

## Running

```sh
cs test --side tests/side/login.side --no-visual --no-reflect          # headless Chrome (--target headless)
cs test --side tests/side/login.side --test "LOGIN-1 Wrong password shows an error"
cs test --side ... --test "LOGIN-1 ..." --steps 3   # only step 3 (also 2-5, 4-, 1,3)
cs test --side ... --headed      # visible Chrome window
cs test --side ... --mobile      # 390×844, touch, mobile user agent
cs test --side ... --target microbrowser   # the Commonshell microbrowser (see cs-web-testing)
cs test --side ... --target android|ios    # a phone through Appium (see cs-appium-testing)
```

`--steps` numbers steps the way the run prints them (comments count). In the microbrowser
and `--target remote` the selected steps go on from the page as it is; a fresh browser
(headless, android, ios) runs the earlier steps first and prints them as `setup`. Values a
skipped `store` step would have set are not there. The MCP `run_web_test` tool takes the
same thing as `steps`.

One command outside any file, in the microbrowser on the page as it is:

```sh
cs exec-step open http://127.0.0.1:3000/login
cs exec-step type id=user sam
cs exec-step '{"command":"assertText","target":"id=msg","value":"Welcome, sam"}'
cs exec-js "document.querySelectorAll('input').length"   # a function body with return also works
cs exec-test '[{"command":"type","target":"id=user","value":"sam"},{"command":"click","target":"id=go"}]'
cs exec-test tests/side/login.side --test "LOGIN-1 ..."   # or a test from a file; - reads stdin
```

`exec-test` runs a case's steps in order like a .side test (a failed `verify*` goes on, any
other failure stops it) and prints each step, then JSON with `steps` and `not_run`.

Both print JSON (`ok`, `error`, `ms`, `url`, `title`, and `value` for exec-js) and exit 1
when the command fails. Variables set by `store` commands carry over to the next
`exec-step` as `${name}`. MCP: `exec_step {command, target, value}`, `exec_test {commands, clear_vars}`, `exec_js {script, args}`,
`page_snapshot {within, text, viewport, changes, target}` (the screen as text lines, each element
with its locator; `target: "android"` for the Android app on screen), `page_find {query}` (the
few best matches), `page_screenshot` (only when the look matters), and for
the file: `side_read`, `side_add_step` (runs the step first, writes it only if it worked),
`side_update_step`, `side_remove_step`. Exec results list new console errors and failed requests.

`--target` is `microbrowser`, `headless` (the default), `external` (a tab of the person's
own Chrome through the Commonshell browser extension, after they click Allow there), `android`
or `ios`.
`--headed` and `--mobile` go with `headless`. The older `--shared-browser` (=
`--target microbrowser`) and `--appium <url> --platform android|ios` still work.

Chrome is managed automatically (chromedriver from PATH, or downloaded to match Chrome).
`cs test` has no Safari or Firefox flag: for them, or a Selenium Grid, start the driver and
point Commonshell at it in `~/.commonshell/config.toml`:

```toml
[test]
webdriver_url = "http://127.0.0.1:4444"   # safaridriver --port 4444, geckodriver --port 4444, a Grid
browser = "safari"                        # or "firefox"
timeout_secs = 5                          # implicit wait for lookups and assertions
# capabilities = { browserName = "safari" }   # replaces the default headless-Chrome ones
```

`safaridriver` needs `safaridriver --enable` once (admin) and Safari's Develop → Allow
Remote Automation. Remove the settings afterwards to get managed Chrome back.
