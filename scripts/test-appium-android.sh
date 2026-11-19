#!/bin/sh
# Run the Android Appium tests (cases in crates/cs-core/tests/manual/appium-android.md).
# Needs a booted emulator and Appium with the UiAutomator2 driver at $APPIUM (default
# http://127.0.0.1:4723). Exits 77 (skipped) when either is missing.
# The tests change settings (Dark theme), so they run on an emulator: the first one on
# adb, or the device ANDROID_SERIAL names (set it to use a phone). Appium itself would
# take the first device attached, which may be the person's own phone.
# See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
APPIUM="${APPIUM:-http://127.0.0.1:4723}"
curl -sf -m 3 "$APPIUM/status" >/dev/null || { echo "SKIP: no Appium at $APPIUM"; exit 77; }
command -v adb >/dev/null 2>&1 || { echo "SKIP: no adb on PATH"; exit 77; }
udid="${ANDROID_SERIAL:-$(adb devices | awk 'NR>1 && $2=="device" && $1 ~ /^emulator-/ {print $1; exit}')}"
[ -n "$udid" ] && adb devices | awk 'NR>1 && $2=="device" {print $1}' | grep -qx "$udid" ||
  { echo "SKIP: no Android emulator on adb (set ANDROID_SERIAL to use a device)"; exit 77; }
echo "Android device: $udid"
home="$(cs_tmp android)"
trap 'rm -rf "$home"; cs_cleanup' EXIT
printf '[test]\ncapabilities = { "appium:udid" = "%s" }\n' "$udid" > "$home/config.toml"
CS_APPIUM_URL="$APPIUM" CS_APPIUM_UDID="$udid" cargo test -q -p cs-core --test appium -- --ignored --test-threads=1
COMMONSHELL_HOME="$home" CS_MEMORY_HOME="$home/memory" "$CS" test --side crates/cs-core/tests/side/android-settings.side \
  --target android --appium "$APPIUM" --app com.android.settings --no-visual --no-reflect
echo "Android Appium: all passed"
