#!/bin/sh
# Side-file test for apps/browser-extension/store-assets/03-active-test-run.png:
# verifies the Chrome Web Store screenshot is a 1280x800 24-bit RGB PNG (no alpha).
set -eu
python3 -I - "$(dirname "$0")/03-active-test-run.png" <<'PY'
import os, struct, sys

path = sys.argv[1]
assert os.path.isfile(path), f"missing {path}"
data = open(path, "rb").read()
assert len(data) >= 26 and data[:8] == b"\x89PNG\r\n\x1a\n" and data[12:16] == b"IHDR", "invalid PNG header"
w, h, bit_depth, color_type = struct.unpack(">IIBB", data[16:26])
assert (w, h) == (1280, 800), f"expected 1280x800, got {w}x{h}"
assert bit_depth == 8 and color_type == 2, f"expected 24-bit RGB (8-bit, color_type=2, no alpha), got bit_depth={bit_depth}, color_type={color_type}"
assert len(data) <= 500 * 1024, f"screenshot too large: {len(data)} bytes"
print(f"ok   {os.path.basename(path)} ({w}x{h}, 24-bit RGB, {len(data) // 1024} KB)")
PY
