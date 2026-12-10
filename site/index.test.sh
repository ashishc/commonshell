#!/bin/sh
# Side-file test for site/index.html (the home page), read as plain HTML with no browser.
# The browser version is tests/commonshell/site-contact.side (scripts/test-site-ui.sh).
# Checks: /muse/ unlisted, GitHub repo linked in header and footer, contact email,
# phone wording names the end-to-end encrypted relay (never "no server" or
# "straight to the Mac"), and agent tasks can use the user's own Claude login.
# Usage: sh site/index.test.sh
set -eu
dir="$(cd "$(dirname "$0")" && pwd)"
page="$dir/index.html"
gh='https://github.com/ashishc/commonshell'
fail=0
bad() { echo "FAIL $1" >&2; fail=1; }
has() { grep -q -- "$1" "$page" || bad "missing: $1"; }
hasnt() { ! grep -q -i -- "$1" "$page" || bad "should not contain: $1"; }

hasnt 'href="/muse/'
hasnt 'cs-muse'
grep -q '/muse/' "$dir/sitemap.xml" && bad 'sitemap lists /muse/'
grep -q '<meta name="robots" content="noindex' "$dir/muse/index.html" || bad '/muse/ is not noindex'

nav="$(sed -n '/<nav aria-label="Main">/,/<\/nav>/p' "$page")"
foot="$(sed -n '/<footer class="site">/,/<\/footer>/p' "$page")"
echo "$nav" | grep -q "href=\"$gh\"" || bad 'header nav has no GitHub link'
echo "$foot" | grep -q "href=\"$gh\"" || bad 'footer has no GitHub link'
echo "$foot" | grep -q 'href="mailto:ashish@commonshell.com"' || bad 'footer has no contact email'
echo "$foot" | grep -q -i 'contact and security reports' || bad 'footer email is not labelled for contact and security'

hasnt 'no server'
hasnt 'straight to'
hasnt 'directly to your Mac'
hasnt 'link to your Mac'
[ "$(grep -c 'end-to-end encrypted relay' "$page")" -ge 3 ] || bad 'phone wording does not name the end-to-end encrypted relay'
has 'your own Claude login'
has "don't need a separate Anthropic API key"

[ "$fail" -eq 0 ] || exit 1
echo "ok   site/index.html: muse unlisted, GitHub and contact linked, relay and Claude login wording"
