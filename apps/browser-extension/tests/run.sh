#!/bin/sh
# Automated tests for the Commonshell Browser Link extension.
#
#   apps/browser-extension/tests/run.sh [case ...]
#
# Runs the policy unit tests, then scripts/test-remote.sh: a stand-in Mac and a
# throwaway Chrome (new temporary profile, extension loaded unpacked), paired
# over the encrypted link. Nothing touches your real Chrome profile.
#
# Env: CS_CHROME (default: /Applications/Google Chrome.app), CS_CHROMEDRIVER
# (default: a chromedriver matching Chrome's version under ~/.commonshell/drivers
# or ~/.pathfinder/drivers, else the one on PATH), CS_HEADED=1 to watch.
set -eu
here=$(cd "$(dirname "$0")" && pwd)

CS_CHROME=${CS_CHROME:-"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"}
export CS_CHROME
if [ ! -x "$CS_CHROME" ]; then echo "Chrome not found at $CS_CHROME (set CS_CHROME)"; exit 2; fi

if [ -z "${CS_CHROMEDRIVER:-}" ]; then
  version=$("$CS_CHROME" --version | awk '{print $NF}')
  for dir in "$HOME/.commonshell/drivers" "$HOME/.pathfinder/drivers"; do
    for cand in "$dir/chromedriver-$version"/*/chromedriver "$dir/chromedriver-$version/chromedriver"; do
      if [ -x "$cand" ]; then CS_CHROMEDRIVER=$cand; break 2; fi
    done
  done
  if [ -z "${CS_CHROMEDRIVER:-}" ]; then CS_CHROMEDRIVER=$(command -v chromedriver || true); fi
fi
if [ -z "${CS_CHROMEDRIVER:-}" ]; then
  echo "No chromedriver for Chrome $version. Get chromedriver-mac-arm64.zip for $version from"
  echo "https://googlechromelabs.github.io/chrome-for-testing/ and set CS_CHROMEDRIVER."
  exit 2
fi
export CS_CHROMEDRIVER
echo "Chrome:       $("$CS_CHROME" --version)"
echo "chromedriver: $CS_CHROMEDRIVER"

echo "== unit tests (popup, policy, popup tool list, recorder, bundle)"
node --test --test-reporter=spec "$here/../popup.test.mjs" "$here/policy.test.mjs" "$here/tools.test.mjs" "$here/recorder.test.mjs" "$here/bundle.test.mjs"

echo "== end-to-end (cs test and the MCP server over the encrypted link)"
cd "$here/../../.." && CS_PREBUILT=${CS_PREBUILT:-} sh scripts/test-remote.sh "$@"
