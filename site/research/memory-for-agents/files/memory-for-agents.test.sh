#!/bin/sh
# Side-file test for memory-for-agents.pdf: a complete PDF (header and %%EOF),
# a plausible size, and no 127.0.0.1 links left from printing a local copy.
# Usage: sh site/research/memory-for-agents/files/memory-for-agents.test.sh
set -eu
cd "$(dirname "$0")"
python3 -I - memory-for-agents.pdf <<'PY'
import sys
b = open(sys.argv[1], "rb").read()
assert b.startswith(b"%PDF-"), "not a PDF"
assert b"%%EOF" in b[-1024:], "truncated PDF"
assert 100_000 < len(b) < 5_000_000, f"size {len(b)}"
for bad in (b"127.0.0.1", b"localhost:", b"file:///"):
    assert bad not in b, f"PDF links to {bad.decode()}"
assert b"commonshell.com" in b, "no commonshell.com links"
print(f"ok   memory-for-agents.pdf: {len(b)} bytes, complete, no local links")
PY
