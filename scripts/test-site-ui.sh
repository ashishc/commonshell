#!/bin/sh
# The website's .side files (tests/commonshell/site-*.side) against site/, served
# as static files on 127.0.0.1. A test whose name says "(run with --mobile)" runs
# with --mobile, the rest at desktop size; each test runs on its own.
# site-download.side is not run: it checks the download page, which isn't in site/.
# PORT: the server's port (default: a free one). See scripts/lib.sh.
set -eu
. "$(dirname "$0")/lib.sh"
port="$(cs_port PORT)"
python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$root/site" > /dev/null 2>&1 &
web=$!
list="$(cs_tmp site-tests)"
trap 'kill $web 2>/dev/null || true; wait $web 2>/dev/null || true; rm -rf "$list" 2>/dev/null || true; cs_cleanup' EXIT
url="http://127.0.0.1:$port"
cs_wait_url "$url/" 10
for f in tests/commonshell/site-*.side; do
  case "$f" in */site-download.side) continue ;; esac
  python3 -I -c 'import json, sys; [print(t["name"]) for t in json.load(open(sys.argv[1]))["tests"]]' "$f" | tr -d '\r' > "$list/names"
  while IFS= read -r t; do
    case "$t" in
      *"(run with --mobile)"*) cs_side "$f" "$url" --test "$t" --mobile ;;
      *) cs_side "$f" "$url" --test "$t" ;;
    esac
  done < "$list/names"
done
echo "site UI: all passed"
