---
name: cs-appium-testing
description: Use when testing a native Android or iOS app, or the mobile web on a real phone, emulator or iOS Simulator, with Commonshell's .side runner through Appium (UiAutomator2 or XCUITest), including setup checks, native locators, swipes, the back button, the keyboard and mobile scripts.
metadata:
  managed-by: commonshell
  version: "3"
---

# Phone testing with Appium

Follow `cs-spec-testing`: manual cases from the spec, each step checked on the device, then
the .side file. Commands and the file format are in `cs-selenium-testing`.

## Check the setup first

```sh
APPIUM=http://127.0.0.1:4723
curl -s $APPIUM/status                      # Appium answers: {"value":{"ready":true,...}}
appium driver list --installed              # uiautomator2 (Android), xcuitest (iOS)
adb devices                                 # Android: an emulator or phone is "device"
xcrun simctl list devices booted            # iOS: a booted simulator
```

Missing pieces: [references/setup.md](references/setup.md) (install drivers, boot an
emulator or `xcrun simctl boot <udid>`, start Appium on 127.0.0.1 only).

## Read the element tree first

Locators must be real, not guessed. Android, cheapest: `cs page --target android --appium
$APPIUM` prints the screen as text lines, one per row, button, field or text, each with a
locator that finds only it (`item "Display & touch · Dark theme…" → xpath=//*[@text='Display & touch']`,
switch states as `[x]`/`[ ]`). `cs page find "dark theme" --target android` gives just the best
matches, and `cs page --changes --target android` after a step only what changed (MCP:
`page_snapshot` / `page_find` with `target: "android"`). It uses the open session it made
before, else starts one that attaches to the app on screen without resetting it.
Raw tree: `adb exec-out uiautomator dump /dev/tty`.
Either platform: `curl $APPIUM/session/<id>/source` while a session is open (Appium
Inspector shows the same tree). Use the names, ids and types you see there.

## Run

```sh
# Native app: an installed app id, or a path/URL to .apk/.aab/.app/.ipa/.zip
cs test --side tests/side/settings.side --target android --app com.android.settings --no-visual --no-reflect
cs test --side tests/side/settings.side --target ios --device "iPhone 17 Pro" --app com.apple.Preferences --no-visual --no-reflect
# Mobile web: no --app (Chrome on Android, Safari on iOS, or --browser NAME)
cs test --side tests/side/shop.side --target ios --device "iPhone 17 Pro" --no-visual --no-reflect
```

`--target` is `android` or `ios`; Appium is http://127.0.0.1:4723 unless `--appium <url>`.
`--device` is the device or simulator name (iOS simulators need one); `--app` and
`--browser` exclude each other; `--headed`, `--mobile` and `--tab` are for other targets.
Extra capabilities (`appium:udid`, `appium:platformVersion`, ...) go in `[test] capabilities`
in `~/.commonshell/config.toml` and are merged on top. The older `--appium <url> --platform
android|ios` still works and means the same.

## Native apps differ from pages

- A native app needs a .side file; locators are native: a bare word is an accessibility id,
  `id=` the resource-id (Android) or name (iOS), plus `-android uiautomator=`,
  `-ios predicate string=`, `-ios class chain=` ([cs-selenium-testing locators](../cs-selenium-testing/references/locators.md)).
- Page-only commands fail: `submit`, `select`, `setWindowSize`, `mouseOver`, `runScript`,
  `executeAsyncScript`, `storeTitle`, `assertTitle`, the `*Selected*` checks; and
  `executeScript` runs only `mobile:` commands. `open` follows a deep link.
- Phone commands: `tap`, `swipeLeft/Right/Up/Down`, `scrollDown/Up`, `back`,
  `hideKeyboard`, `check`/`uncheck` on switches.
- `mobile:` scripts take their JSON arguments **in the target after the name**
  (`mobile: startActivity {"action": "android.settings.DISPLAY_SETTINGS"}`); value is a
  variable for the result. List: [references/phone-commands.md](references/phone-commands.md).

## Known pitfalls

- **iOS 26 Settings rows are `XCUIElementTypeButton`, not `Cell`.** Don't locate rows by
  Cell type.
- **iOS switches:** target the settings row by its accessibility id (`Wi-Fi`): `check`,
  `uncheck`, `assertChecked` and `assertNotChecked` use the switch inside the row, the one
  that actually flips. A plain `click` on the row doesn't flip it.
- **`hideKeyboard` on iOS** retries with the usual key names (Done, Search, Return, Go,
  Next) when XCUITest can't tell how to dismiss the keyboard. For a key with another name,
  use `executeScript` `mobile: hideKeyboard {"keys": ["<key name>"]}`.
- **Android `startActivity`** takes an intent action as `{"action": "..."}`; `intent` means
  a component, and an action there fails with "unable to resolve Intent".
- **Typing right after a tap** into a field that animates in (Android Settings search)
  fails with "invalid element state": `waitForElementEditable` first.
- **Swipes in mobile Safari/Chrome:** a page without
  `<meta name="viewport" content="width=device-width">` zooms when a field is focused, so a
  scroll pans the zoomed view and `window.scrollY` stays 0. Add the meta tag to fixtures.
- Native runs report no console errors, URL or title; check state with assertions, or from
  outside (`adb shell ...`, `xcrun simctl ...`) when the spec is about the system.
