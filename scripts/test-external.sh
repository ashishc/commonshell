#!/bin/sh
# End-to-end test of `cs test --target external`: the real runner, the
# Commonshell Browser Link extension and a throwaway Chrome (new temporary
# --user-data-dir, extension loaded with Extensions.loadUnpacked, headless).
# Cases: pass, deny, timeout, tab_closed, unsupported
# (apps/browser-extension/tests/cs-test-e2e.mjs; manual cases in manual-cs-test.md).
#
#   scripts/test-external.sh [case ...]      CS_HEADED=1 to watch
#
# Never uses the person's Chrome profile or Commonshell app: every `cs test`
# gets its own COMMONSHELL_HOME, and everything listens on 127.0.0.1.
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
[ -n "${CS_PREBUILT:-}" ] || cargo build -q -p cs-cli
CS_BIN="$CS" node apps/browser-extension/tests/cs-test-e2e.mjs "$@"
