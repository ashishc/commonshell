#!/bin/sh
# Runs a .side file on one Android phone or emulator, which you must name:
#   phone.sh <serial> <app id or .apk> <file.side>        (serials: adb devices)
#
# `cs test --device` does not choose the phone: with two attached, Appium takes the
# first, which can be someone's own. So this starts its own Appium, locked to <serial>.
set -eu
[ $# -eq 3 ] || { echo "usage: phone.sh <serial> <app id or .apk> <file.side>" >&2; exit 2; }
SERIAL="$1" APP="$2" SIDE="$3" PORT="${APPIUM_PORT:-4725}"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
ADB="${ADB:-$ANDROID_HOME/platform-tools/adb}"

[ "$("$ADB" -s "$SERIAL" get-state 2>/dev/null)" = device ] || { echo "no ready device \"$SERIAL\"; see: $ADB devices" >&2; exit 1; }
if curl -sf "http://127.0.0.1:$PORT/status" >/dev/null; then
  echo "port $PORT already has an Appium, which may be locked to another phone; stop it or set APPIUM_PORT" >&2; exit 1
fi

LOG="$(mktemp)"
appium --address 127.0.0.1 --port "$PORT" --default-capabilities "{\"appium:udid\":\"$SERIAL\"}" >"$LOG" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true' EXIT INT TERM
n=0
until curl -sf "http://127.0.0.1:$PORT/status" >/dev/null; do
  n=$((n + 1)); [ $n -lt 60 ] || { echo "Appium did not start; log: $LOG" >&2; exit 1; }
  sleep 0.5
done
"${CS:-cs}" test --side "$SIDE" --target android --appium "http://127.0.0.1:$PORT" --app "$APP" --no-visual --no-reflect
