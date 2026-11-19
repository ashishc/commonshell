# Appium on the Android emulator: manual test cases

Setup: AVD `oa_test` (Android 16) booted, Appium 4 + UiAutomator2 on 127.0.0.1:4799
(`ANDROID_HOME=~/Library/Android/sdk`). Run with
`cs test --side <file> --appium http://127.0.0.1:4799 --platform android [--app com.android.settings]`.
Cases A and B (Settings navigation, search typing, scrolling, back, hideKeyboard, Chrome
type/tap/scroll) are the ignored tests in crates/cs-core/tests/appium.rs.

## C. Native switch (--app com.android.settings)

1. `executeScript mobile: startActivity {"action": "android.settings.DISPLAY_SETTINGS"}` opens
   Display; `waitForElementVisible Dark theme` (accessibility id) passes.
2. `assertNotChecked Dark theme` passes (off by default).
3. `check Dark theme`, then `assertChecked Dark theme` passes and the screen turns dark.
4. `uncheck Dark theme`, then `assertNotChecked Dark theme` passes.
5. `assertElementPresent id=com.android.settings:id/switchWidget` passes (native id locator).
6. `uiautomator=new UiSelector().text("Dark theme")` finds the row title.
