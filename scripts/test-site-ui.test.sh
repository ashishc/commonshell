#!/bin/sh
# Self-test for scripts/test-site-ui.sh: it picks --mobile by the test's name, so
# every phone-width site test must say "(run with --mobile)" in its name, and no
# desktop-width one may. Fails on a site-*.side test that breaks that.
set -eu
cd "$(dirname "$0")/.."
python3 -I - tests/commonshell/site-*.side <<'PY'
import json, re, sys
bad = []
for f in sys.argv[1:]:
    if f.endswith("site-download.side"):
        continue
    for t in json.load(open(f))["tests"]:
        sizes = [c["target"] for c in t["commands"] if c["command"] == "setWindowSize"]
        phone = any(int(s.split("x")[0]) < 500 for s in sizes) or bool(re.search(r"\bphone\b", t["name"]))
        if phone != ("(run with --mobile)" in t["name"]):
            bad.append(f"{f}: {t['name']}")
for b in bad:
    print("site test name doesn't match its width:", b, file=sys.stderr)
sys.exit(1 if bad else 0)
PY
echo "ok   site tests say when they need --mobile"
