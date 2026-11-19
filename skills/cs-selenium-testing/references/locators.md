# Locators

What a target means depends on whether the session drives a web page or a native app
(Appium with `--app`). Recorded alternatives in `targets` are tried after the main one.

## In a web page

| Target | Strategy |
|--------|----------|
| `css=#cart > .total` | CSS selector |
| `xpath=//button[.='Pay']` or bare `//...`, `(//...)[2]` | XPath |
| `id=total` | `[id="total"]` |
| `name=q` | `[name="q"]` |
| `linkText=Sign in` or `link=Sign in` | exact link text |
| `partialLinkText=Sign` | link text containing |
| bare `#id`, `.class`, `[attr]` | CSS selector |
| any other bare word, e.g. `total` | treated as an id: `[id="total"]` |

Prefer, in order: `css=[data-testid=...]`, `id=`, `name=`, ARIA (`css=[aria-label="Close"]`),
visible text via XPath (`xpath=//button[normalize-space(.)='Pay']`). Avoid generated class
names and long positional paths.

## In a native app (Appium)

| Target | Strategy |
|--------|----------|
| `accessibility id=Login` or `accessibilityId=Login`, or a bare word | accessibility id (Android content-desc, iOS name/label) |
| `id=com.example:id/login` | native id (Android resource-id; iOS name) |
| `name=Done` | element name |
| `class=android.widget.EditText` or `className=...` | class name |
| `xpath=//XCUIElementTypeButton[@name='OK']` or bare `//...` | XPath (slow on big trees) |
| `-android uiautomator=new UiSelector().text("Wi-Fi")` or `uiautomator=...` | UiAutomator2 selector |
| `-ios predicate string=label == "Wi-Fi"` or `predicate=...` | iOS predicate |
| `` -ios class chain=**/XCUIElementTypeButton[`label == "Wi-Fi"`] `` or `classChain=...` | iOS class chain |

The Appium strategies (`accessibility id=`, `-android uiautomator=`, `-ios ...=`) also work
in a page, but only mean something to Appium. `css=` and `linkText=` don't work in a
native app.
