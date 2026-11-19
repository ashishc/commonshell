# Phone commands and `mobile:` scripts

## Built-in phone commands

| Command | Target | Value | What it does |
|---------|--------|-------|--------------|
| `tap` | loc | | Same as `click`. |
| `swipeLeft`, `swipeRight`, `swipeUp`, `swipeDown` | loc, or empty | `200` px or `40%` | A one-finger touch drag in that direction, from the element (default 150 px) or across the screen's middle (default half the screen). |
| `scrollDown`, `scrollUp` | loc, or empty | same | `scrollDown` drags up, so content below comes into view. |
| `back` | | | Android system back; in mobile web the browser's back. |
| `hideKeyboard` | | | `mobile: hideKeyboard`; on iOS, retried with the usual key names (Done, Search, Return, Go, Next). |
| `check`, `uncheck` | loc of a switch/checkbox, or an iOS settings row | | Reads Android `checked` or the iOS switch `value`, clicks only when it differs. On iOS it uses the switch inside the row. |
| `assertChecked`, `assertNotChecked` | loc | | Same state check. |
| `open` | deep link (`myapp://orders/42`) | | Empty target does nothing in a native app. |

## `mobile:` scripts through `executeScript`

Target: `mobile: <name>` then, optionally, one JSON object of arguments. Value: an optional
variable name for the result. In a native app this is the only kind of script that runs.

```json
{"command": "executeScript", "target": "mobile: startActivity {\"action\": \"android.settings.DISPLAY_SETTINGS\"}", "value": ""}
{"command": "executeScript", "target": "mobile: getDeviceTime", "value": "now"}
{"command": "executeScript", "target": "mobile: hideKeyboard {\"keys\": [\"Send\"]}", "value": ""}
```

Inside the .side file's JSON the inner quotes are escaped (`\"`). Arguments must be one JSON
object; the run fails with "the arguments of ... must be a JSON object" otherwise.

Run against Commonshell's runner so far: `mobile: startActivity` (Android),
`mobile: hideKeyboard` (both) and `mobile: getDeviceTime` (Android). The others below come
from the Appium drivers' documentation and are not verified here: check one step on its
own before putting it in a case.

### Android (UiAutomator2)

| Script | Arguments |
|--------|-----------|
| `mobile: startActivity` | `{"action": "android.settings.WIFI_SETTINGS"}` for an intent action; `{"intent": "com.example/.MainActivity"}` for a component |
| `mobile: activateApp` / `mobile: terminateApp` | `{"appId": "com.example.shop"}` |
| `mobile: shell` | `{"command": "cmd", "args": ["uimode", "night"]}` (needs Appium started with `--allow-insecure=adb_shell`; ask first) |
| `mobile: pressKey` | `{"keycode": 4}` (4 = back, 3 = home, 66 = enter) |
| `mobile: scrollGesture` | `{"left": 0, "top": 300, "width": 1000, "height": 1200, "direction": "down", "percent": 1.0}` |
| `mobile: getDeviceTime` | none |

### iOS (XCUITest)

| Script | Arguments |
|--------|-----------|
| `mobile: activateApp` / `mobile: terminateApp` | `{"bundleId": "com.apple.Preferences"}` |
| `mobile: hideKeyboard` | `{"keys": ["Send"]}`, the key that dismisses it (the `hideKeyboard` command already tries the usual ones) |
| `mobile: scroll` | `{"direction": "down"}`, or `{"predicateString": "label == \"Privacy\""}` |
| `mobile: swipe` | `{"direction": "left"}` |
| `mobile: pressButton` | `{"name": "home"}` |
| `mobile: getDeviceTime` | none |

The drivers' own documentation lists every `mobile:` command; check it, and the driver
version (`appium driver list --installed`), before relying on one not tested here.
