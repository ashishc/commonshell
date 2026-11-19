---
name: cs-selenium-testing
description: Use when writing, reading or fixing Selenium IDE .side files for Commonshell's runner (cs test --side), when choosing a command or locator for a step, or when running .side tests in a WebDriver browser (headless or headed Chrome, mobile emulation, Safari, Firefox or a Selenium Grid).
metadata:
  managed-by: commonshell
  version: "3"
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
cs test --side ... --headed      # visible Chrome window
cs test --side ... --mobile      # 390×844, touch, mobile user agent
cs test --side ... --target microbrowser   # the Commonshell microbrowser (see cs-web-testing)
cs test --side ... --target android|ios    # a phone through Appium (see cs-appium-testing)
```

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
