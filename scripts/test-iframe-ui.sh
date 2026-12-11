#!/bin/sh
# A sign-in form in a cross-origin frame (tests/commonshell/iframe-field-check.side;
# fixture and cases in tests/commonshell/fixtures/iframe-login/README.md): a copy of the
# fixture served on two origins, 127.0.0.1:<outer> and localhost:<inner>.
# OUTER_PORT, INNER_PORT: default free ones. See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
outer="$(cs_port OUTER_PORT)" inner="$(cs_port INNER_PORT)"
tmp="$(cs_tmp iframe)"
for f in tests/commonshell/fixtures/iframe-login/*.html; do
  sed "s#localhost:4321#localhost:$inner#g" "$f" > "$tmp/$(basename "$f")"
done
sed -e "s#127.0.0.1:4320#127.0.0.1:$outer#g" -e "s#localhost:4321#localhost:$inner#g" \
  tests/commonshell/iframe-field-check.side > "$tmp/iframe-field-check.side"
python3 -I -m http.server "$outer" --bind 127.0.0.1 --directory "$tmp" > /dev/null 2>&1 &
a=$!
python3 -I -m http.server "$inner" --bind 127.0.0.1 --directory "$tmp" > /dev/null 2>&1 &
b=$!
trap 'kill $a $b 2>/dev/null || true; wait $a $b 2>/dev/null || true; rm -rf "$tmp" 2>/dev/null || true; cs_cleanup' EXIT
cs_wait_url "http://127.0.0.1:$outer/outer.html" 10
cs_wait_url "http://127.0.0.1:$inner/inner.html" 10
cs_side "$tmp/iframe-field-check.side"
echo "iframe field UI: all passed"
