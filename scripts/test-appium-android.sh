#!/bin/sh
# Run the Android Appium tests (cases in crates/cs-core/tests/manual/appium-android.md).
# Needs a booted emulator and Appium with the UiAutomator2 driver at $APPIUM.
set -e
cd "$(dirname "$0")/.."
APPIUM=${APPIUM:-http://127.0.0.1:4799}
CS=${CS:-target/debug/cs}
CS_APPIUM_URL=$APPIUM cargo test -q -p cs-core --test appium -- --ignored --test-threads=1
"$CS" test --side crates/cs-core/tests/side/android-settings.side --appium "$APPIUM" --platform android --app com.android.settings --no-visual --no-reflect
echo "Android Appium: all passed"
