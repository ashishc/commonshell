#!/bin/sh
# Side-file test for evidence.csv: the header, 14 fields per row, an https://
# source URL on every row, ids 1..n in order, and no local paths.
# Usage: sh site/research/memory-for-agents/files/evidence.test.sh
set -eu
cd "$(dirname "$0")"
python3 -I - evidence.csv <<'PY'
import csv, re, sys
rows = list(csv.reader(open(sys.argv[1], encoding="utf-8", newline="")))
head = ["id","study","status","domain","benchmark","model","memory_setup","who_picks_memory","metric","without_memory","with_memory","change","source_location","url"]
assert rows[0] == head, f"header {rows[0]}"
body = rows[1:]
assert len(body) >= 60, f"only {len(body)} rows"
for i, r in enumerate(body, 1):
    assert len(r) == 14, f"row {i}: {len(r)} fields"
    assert r[0] == str(i), f"row {i}: id {r[0]}"
    assert r[13].startswith("https://"), f"row {i}: url {r[13]}"
src = open(sys.argv[1], encoding="utf-8").read()
assert not re.search(r"/Users/|127\.0\.0\.1|file://", src), "local path"
print(f"ok   evidence.csv: {len(body)} rows x 14 fields, every row sourced")
PY
