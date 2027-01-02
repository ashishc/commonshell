#!/bin/sh
# Side-file test for references.bib: at least 34 entries, unique keys, each with
# a title, author, year and an https:// url or doi, and no local paths.
# Usage: sh site/research/memory-for-agents/files/references.test.sh
set -eu
cd "$(dirname "$0")"
python3 -I - references.bib <<'PY'
import re, sys
src = open(sys.argv[1], encoding="utf-8").read()
entries = re.split(r"(?m)^@", src)[1:]
assert len(entries) >= 34, f"only {len(entries)} entries"
keys = [re.match(r"\w+\{([^,]+),", e).group(1) for e in entries]
assert len(keys) == len(set(keys)), "duplicate keys"
for k, e in zip(keys, entries):
    for field in ("title", "author", "year"):
        assert re.search(rf"(?im)^\s*{field}\s*=", e), f"{k}: no {field}"
    assert re.search(r"(?im)^\s*(url\s*=\s*\{https://|doi\s*=)", e), f"{k}: no https url or doi"
assert not re.search(r"/Users/|127\.0\.0\.1|file://", src), "local path"
print(f"ok   references.bib: {len(entries)} entries, unique keys, all linked")
PY
