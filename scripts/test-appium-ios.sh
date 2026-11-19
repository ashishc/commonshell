#!/bin/sh
# Run the iOS Appium .side tests (cases in crates/cs-core/tests/manual/appium-ios.md).
# Needs a booted simulator named $DEVICE and Appium with the XCUITest driver at $APPIUM
# (default http://127.0.0.1:4723). Exits 77 (skipped) when either is missing.
# PAGE_PORT: the Safari test's page server, default 8765 (the .side file's url). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
APPIUM="${APPIUM:-http://127.0.0.1:4723}"
DEVICE="${DEVICE:-iPhone 17 Pro}"
SIDE=crates/cs-core/tests/side
curl -sf -m 3 "$APPIUM/status" >/dev/null || { echo "SKIP: no Appium at $APPIUM"; exit 77; }
# The booted simulator's udid and iOS version: without them XCUITest makes a new
# simulator for the newest iOS the SDK has, and boots it, instead of using this one.
booted="$(xcrun simctl list devices booted 2>/dev/null | awk -v d="$DEVICE (" '
  /^-- iOS / {v=$3} index($0, d) && /\(Booted\)/ {match($0, /\([0-9A-F-]+\)/); print substr($0, RSTART+1, RLENGTH-2), v; exit}')"
[ -n "$booted" ] || { echo "SKIP: no booted simulator named $DEVICE"; exit 77; }
udid="${booted% *}" version="${booted#* }"
echo "iOS simulator: $DEVICE, iOS $version, $udid"
home="$(cs_tmp ios)"
# webviewConnectTimeout: how long Safari may take to show up in the remote debugger at
# the start of the Safari test (default 5 s, too short on a busy Mac); it goes on as
# soon as Safari is there.
printf '[test]\ncapabilities = { "appium:udid" = "%s", "appium:platformVersion" = "%s", "appium:webviewConnectTimeout" = 30000 }\n' \
  "$udid" "$version" > "$home/config.toml"
export COMMONSHELL_HOME="$home" CS_MEMORY_HOME="$home/memory"
# The Safari test's page, served on this Mac only (the simulator shares its network).
page_port="${PAGE_PORT:-8765}"
page="$(cs_tmp ios-page)"
cp "$SIDE/ios-page.html" "$page/index.html"
python3 -I -m http.server "$page_port" --bind 127.0.0.1 --directory "$page" >/dev/null 2>&1 &
server=$!
trap 'kill $server 2>/dev/null || true; rm -rf "$page" "$home"; cs_cleanup' EXIT
cs_wait_url "http://127.0.0.1:$page_port/" 10
"$CS" test --side "$SIDE/ios-settings.side" --target ios --appium "$APPIUM" --device "$DEVICE" --app com.apple.Preferences --no-visual --no-reflect
"$CS" test "http://127.0.0.1:$page_port/" --side "$SIDE/ios-safari.side" --target ios --appium "$APPIUM" --device "$DEVICE" --no-visual --no-reflect
echo "iOS Appium: all passed"
