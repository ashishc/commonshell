#!/bin/sh
# Side-file test for site/og/commonshell.png: verifies the Open Graph / Twitter
# social share image exists, is a valid 1200x630 PNG, and stays lightweight.
# Usage: sh site/og/commonshell.test.sh
set -eu
cd "$(dirname "$0")/../.."
python3 -I - site/og/commonshell.png <<'PY'
import os, struct, sys

path = sys.argv[1]
fail = []
def check(ok, msg):
    print(("ok   " if ok else "FAIL ") + msg)
    if not ok:
        fail.append(msg)

check(os.path.isfile(path), "site/og/commonshell.png exists")
data = open(path, "rb").read()
check(len(data) >= 24 and data[:8] == b"\x89PNG\r\n\x1a\n" and data[12:16] == b"IHDR", "valid PNG header")
w, h = struct.unpack(">II", data[16:24])
check((w, h) == (1200, 630), f"dimensions are 1200x630 (got {w}x{h})")
check(len(data) <= 250 * 1024, f"file size <= 250 KB (got {len(data) // 1024} KB)")
sys.exit(1 if fail else 0)
PY
echo "site/og/commonshell.png: all checks passed"
