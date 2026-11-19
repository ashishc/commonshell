#!/bin/sh
# Run the Android Appium tests (cases in crates/pf-core/tests/manual/appium-android.md).
# Needs a booted emulator and Appium with the UiAutomator2 driver at $APPIUM.
set -e
cd "$(dirname "$0")/.."
APPIUM=${APPIUM:-http://127.0.0.1:4799}
PF=${PF:-target/debug/pf}
PF_APPIUM_URL=$APPIUM cargo test -q -p pf-core --test appium -- --ignored --test-threads=1
"$PF" test --side crates/pf-core/tests/side/android-settings.side --appium "$APPIUM" --platform android --app com.android.settings --no-visual --no-reflect
echo "Android Appium: all passed"
