#!/bin/sh
# Run the Android Appium tests (cases in crates/cs-core/tests/manual/appium-android.md).
# Needs a booted emulator (or a device on adb) and Appium with the UiAutomator2 driver at
# $APPIUM (default http://127.0.0.1:4723). Exits 77 (skipped) when either is missing.
# See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
APPIUM="${APPIUM:-http://127.0.0.1:4723}"
curl -sf -m 3 "$APPIUM/status" >/dev/null || { echo "SKIP: no Appium at $APPIUM"; exit 77; }
command -v adb >/dev/null 2>&1 && adb devices | awk 'NR>1 && $2=="device"' | grep -q . ||
  { echo "SKIP: no Android device or emulator on adb"; exit 77; }
trap 'cs_cleanup' EXIT
CS_APPIUM_URL="$APPIUM" cargo test -q -p cs-core --test appium -- --ignored --test-threads=1
"$CS" test --side crates/cs-core/tests/side/android-settings.side --target android --appium "$APPIUM" --app com.android.settings --no-visual --no-reflect
echo "Android Appium: all passed"
