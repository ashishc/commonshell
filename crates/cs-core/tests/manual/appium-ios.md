# Appium on the iPhone Simulator: manual test cases

Setup: an iPhone 17 Pro simulator (iOS 26.5) booted, Appium 4 + XCUITest driver on
127.0.0.1:4799. Run with
`cs test --side <file> --appium http://127.0.0.1:4799 --platform ios --device "iPhone 17 Pro" [--app com.apple.Preferences]`.
The first session builds WebDriverAgent and can take several minutes.

## A. Native app: Settings (--app com.apple.Preferences)

1. `waitForElementVisible General` (accessibility id) passes.
2. `tap General`, then `waitForElementVisible About` passes.
3. `back`, then `waitForElementVisible General` passes again.
4. `assertElementPresent predicate=label == "General"` passes.
5. `assertElementPresent classChain=**/XCUIElementTypeButton[`label == "General"`]` passes (on iOS 26 a Settings row is a Button, not a Cell).
6. `scrollDown`, then `scrollUp`: both pass and General is visible again.
7. `assertTitle Settings` fails with a clear "needs a web page" style error, not a crash.

## B. Native field value and switch (--app com.apple.Preferences)

1. Tap the Settings search field and `type` "Keyboard". `assertValue` on the field gives "Keyboard".
2. `hideKeyboard` passes.
3. In General → Keyboard, the "Character Preview" switch (KeyboardAllowPaddle): `assertChecked` passes (on by
   default), `uncheck` turns it off and `assertNotChecked` passes, `check` turns it back on.

## C. Mobile Safari (no --app)

1. `open` a page served from the Mac with a text box, a button and a long body.
2. `type` into the box, then `assertValue` reads it back.
3. `tap` the button. `assertText` shows the text it writes.
4. `scrollDown`. `executeScript return window.scrollY` is greater than 0.
5. `assertTitle` matches the page title.
