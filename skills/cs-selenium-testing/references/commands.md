# Commands Commonshell's .side runner supports

From `SUPPORTED` in the runner. "Web only" commands fail in a native app (Appium `--app`).
`loc` is a locator ([locators.md](locators.md)); `var` a variable name, used later as `${var}`.
Lookups and assertions retry for the implicit wait (`test.timeout_secs`, default 5 s).

## Navigation and input

| Command | Target | Value | Notes |
|---------|--------|-------|-------|
| `open` | URL or `/path` | | Relative to the file's `url`. In a native app: a deep link (`myapp://cart`); empty does nothing. |
| `click`, `clickAt`, `tap` | loc | | All three click (tap on a phone). `clickAt` ignores coordinates. |
| `doubleClick`, `doubleClickAt` | loc | | |
| `mouseOver` | loc | | Web only. |
| `type` | loc | text | Clears the field first. `${KEY_ENTER}` etc. allowed. |
| `sendKeys` | loc | text/keys | Doesn't clear. |
| `select` | loc of `<select>` | `label=Text`, `value=v`, `index=0`, or a bare label | Web only. |
| `check`, `uncheck` | loc | | Clicks only if the state differs. Works on native switches. |
| `submit` | loc (form or field in it) | | Web only. |
| `setWindowSize` | `1280x800` | | Web only. |
| `pause` | milliseconds | | Default 1000. Prefer a `waitFor*`. |

Keys for `type`/`sendKeys`: `${KEY_ENTER}`, `${KEY_TAB}`, `${KEY_ESC}`/`${KEY_ESCAPE}`,
`${KEY_BACKSPACE}`, `${KEY_DELETE}`, `${KEY_UP}`, `${KEY_DOWN}`, `${KEY_LEFT}`,
`${KEY_RIGHT}`, `${KEY_HOME}`, `${KEY_END}`, `${KEY_PAGE_UP}`/`${KEY_PGUP}`,
`${KEY_PAGE_DOWN}`/`${KEY_PGDN}`.

## Touch and phone commands (Commonshell extensions)

| Command | Target | Value | Notes |
|---------|--------|-------|-------|
| `swipeLeft`, `swipeRight`, `swipeUp`, `swipeDown` | loc to start on, or empty for the screen's middle | distance: px or `N%` of the screen | Default 150 px from an element, half the screen otherwise. The finger moves in the named direction. |
| `scrollDown`, `scrollUp` | same | same | `scrollDown` moves the finger up, so content below comes into view. |
| `back` | | | Browser back, or Android's system back. |
| `hideKeyboard` | | | Appium only (`mobile: hideKeyboard`). |

## Scripts and variables

| Command | Target | Value | Notes |
|---------|--------|-------|-------|
| `executeScript`, `runScript` | JavaScript (use `return`) | var (optional) | Stores the result. In a native app only `mobile: <name> {json args}` runs; `runScript` is web only. |
| `executeAsyncScript` | JavaScript calling `arguments[arguments.length-1](result)` | var (optional) | Web only. |
| `store` | text | var | |
| `storeText` | loc | var | Visible text. |
| `storeValue` | loc | var | Field value (native: `value` attribute or text). |
| `storeAttribute` | `loc@attribute` | var | Null if absent. |
| `storeTitle` | | var | Web only. |
| `storeXpathCount` | XPath (`xpath=` optional) | var | |
| `echo` | text (`${var}` allowed) | | Goes to the run's log, not to `cs test` output. |

## Assertions

`assert*` stops the test on failure; `verify*` records the failure and continues.

| Command | Target | Value |
|---------|--------|-------|
| `assert`, `verify` | var name | expected value |
| `assertText`, `verifyText` | loc | expected text (exact, whitespace collapsed) |
| `assertNotText`, `verifyNotText` | loc | text it must not be |
| `assertTitle`, `verifyTitle` | **expected title** | (empty) — web only |
| `assertValue`, `verifyValue` | loc | expected value (exact) |
| `assertElementPresent`, `verifyElementPresent` | loc | |
| `assertElementNotPresent`, `verifyElementNotPresent` | loc | |
| `assertChecked`, `verifyChecked`, `assertNotChecked`, `verifyNotChecked` | loc | |
| `assertEditable`, `verifyEditable`, `assertNotEditable`, `verifyNotEditable` | loc | (checked once, no retry) |
| `assertSelectedValue`, `verifySelectedValue`, `assertNotSelectedValue`, `verifyNotSelectedValue` | loc of `<select>` | option value — web only |
| `assertSelectedLabel`, `verifySelectedLabel` | loc of `<select>` | option text — web only |

## Waits

| Command | Target | Value |
|---------|--------|-------|
| `waitForElementPresent`, `waitForElementNotPresent` | loc | timeout ms (default 15000) |
| `waitForElementVisible`, `waitForElementNotVisible` | loc | timeout ms (default 15000); gone counts as not visible |
| `waitForElementEditable`, `waitForElementNotEditable` | loc | timeout ms (default 15000) |
| `waitForText` | loc | **expected text** (timeout fixed at 15 s) |

## Not supported

Anything not listed, including `assertAttribute`, `assertAlert`, `selectFrame`,
`selectWindow`, `dragAndDropToObject`, control flow (`if`, `while`, `times`, `do`), and
`run`. Workarounds: `storeAttribute` + `assert`; `executeScript` returning a string +
`assert`; a separate test per branch.
