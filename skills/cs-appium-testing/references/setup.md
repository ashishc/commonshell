# Appium setup

Ask before installing anything on the person's machine. Bind every server to 127.0.0.1.

## Appium and its drivers

```sh
npm install -g appium            # or a local install: npm install appium (then npx appium)
appium driver install uiautomator2   # Android
appium driver install xcuitest       # iOS (macOS with Xcode)
appium driver list --installed
appium --address 127.0.0.1 --port 4723   # pick another port if 4723 is taken
curl -s http://127.0.0.1:4723/status
```

`APPIUM_HOME` chooses where drivers live; use the same value for `driver install` and for
the server. For Android, Appium needs `ANDROID_HOME` (on macOS usually
`~/Library/Android/sdk`).

## Android emulator

```sh
$ANDROID_HOME/emulator/emulator -list-avds
$ANDROID_HOME/emulator/emulator -avd <name> -no-window -no-audio &   # headless; drop -no-window to watch
adb wait-for-device && adb shell getprop sys.boot_completed           # 1 when ready
adb devices
```

A physical phone works too: USB debugging on, then it shows in `adb devices`. Several
devices: set `appium:udid` in `[test] capabilities`.

## iOS Simulator

```sh
xcrun simctl list devices available
xcrun simctl boot <udid>           # or the device name
xcrun simctl list devices booted
open -a Simulator                  # optional, to watch (if Simulator.app exists)
```

Pass the simulator's name with `--device "iPhone 17 Pro"`. The first XCUITest session
builds WebDriverAgent and can take minutes; later ones start in seconds. Installed apps by
bundle id: `com.apple.Preferences` (Settings), `com.apple.mobilesafari`.

## Capabilities Commonshell sends

- Always `platformName` (`Android`/`iOS`) and `appium:automationName`
  (`UiAutomator2`/`XCUITest`).
- `--app com.example.shop` (an id): `appium:appPackage` (Android) or `appium:bundleId` (iOS).
- `--app ./build/app.apk` (a path or URL): `appium:app`, made absolute when the file exists.
- No `--app`: `browserName` from `--browser`, default `Chrome` (Android) or `Safari` (iOS).
- `--device`: `appium:deviceName`.
- Anything in `[test] capabilities` in `~/.commonshell/config.toml` is merged on top:

```toml
[test]
capabilities = { "appium:udid" = "emulator-5554", "appium:platformVersion" = "16" }
```

The same setting replaces the default capabilities of desktop (non-Appium) runs, so take it
out again before running web tests in Chrome.

## Resetting state

Settings changed by a test stay changed. Undo them from outside after the run, e.g.
Android dark theme: check with `adb shell cmd uimode night`, reset with
`adb shell cmd uimode night no`; iOS: `xcrun simctl ui <udid> appearance light`.
