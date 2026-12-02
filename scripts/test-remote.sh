#!/bin/sh
# End-to-end test of the Commonshell Browser Link: the extension in a
# throwaway Chrome, reached with its connection code over the end-to-end
# encrypted link by `cs test --target remote` and by the agents' MCP server
# (apps/browser-mcp). The link goes through the public iroh relays (outbound
# only), so this needs the internet.
# Cases: pass, deny, page_closed, tab_closed, forged, mcp, access, new_code
# (apps/browser-extension/tests/cs-remote-e2e.mjs).
#
#   scripts/test-remote.sh [case ...]      CS_HEADED=1 to watch
#
# Exits 77 (skipped) without Google Chrome, chromedriver or node.
set -eu
. "$(dirname "$0")/lib.sh"
CS_CHROME=${CS_CHROME:-"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"}
export CS_CHROME
[ -x "$CS_CHROME" ] || { echo "skip: no Chrome at $CS_CHROME"; exit 77; }
command -v node >/dev/null 2>&1 || { echo "skip: no node"; exit 77; }
CS_CHROMEDRIVER=${CS_CHROMEDRIVER:-$(command -v chromedriver || true)}
[ -n "$CS_CHROMEDRIVER" ] || { echo "skip: no chromedriver"; exit 77; }
export CS_CHROMEDRIVER
if [ -z "${CS_PREBUILT:-}" ]; then
  cargo build -q -p cs-cli
  [ -f apps/browser-extension/pkg/cs_web_bg.wasm ] || sh scripts/build-extension.sh
fi
CS_BIN="$CS" node apps/browser-extension/tests/cs-remote-e2e.mjs "$@"
