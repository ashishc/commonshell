#!/bin/sh
# Run the iOS Appium .side tests (cases in crates/cs-core/tests/manual/appium-ios.md).
# Needs a booted simulator named $DEVICE and Appium with the XCUITest driver at $APPIUM.
set -e
cd "$(dirname "$0")/.."
APPIUM=${APPIUM:-http://127.0.0.1:4799}
DEVICE=${DEVICE:-iPhone 17 Pro}
CS=${CS:-target/debug/cs}
SIDE=crates/cs-core/tests/side
# The Safari test's page, served on this Mac only (the simulator shares its network).
PAGE=$(mktemp -d)
cp "$SIDE/ios-page.html" "$PAGE/index.html"
python3 -m http.server 8765 --bind 127.0.0.1 --directory "$PAGE" >/dev/null 2>&1 &
SERVER=$!
trap 'kill $SERVER; rm -rf "$PAGE"' EXIT
sleep 1
"$CS" test --side "$SIDE/ios-settings.side" --appium "$APPIUM" --platform ios --device "$DEVICE" --app com.apple.Preferences --no-visual --no-reflect
"$CS" test --side "$SIDE/ios-safari.side" --appium "$APPIUM" --platform ios --device "$DEVICE" --no-visual --no-reflect
echo "iOS Appium: all passed"
