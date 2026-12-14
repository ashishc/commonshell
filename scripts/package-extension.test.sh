#!/bin/sh
# Side-file test for scripts/package-extension.sh.
set -eu
cd "$(dirname "$0")/.."

out=$(sh scripts/package-extension.sh | head -n 1)
[ -f "$out" ] || { echo "missing zip: $out" >&2; exit 1; }
trap 'rm -f "$out"' EXIT

listing=$(unzip -Z1 "$out")
for req in manifest.json background.js bundle.js popup.html popup.js client/index.mjs client/server.mjs client/movie.mjs pkg/cs_web.js pkg/cs_web_bg.wasm icons/icon-128.png; do
  printf '%s\n' "$listing" | grep -Fxq "$req" || { echo "zip missing $req" >&2; exit 1; }
done

if printf '%s\n' "$listing" | grep -q '\.test\.'; then
  echo "zip leaked a test file" >&2
  exit 1
fi

unzip -p "$out" manifest.json | node -e '
  const fs = require("node:fs");
  const m = JSON.parse(fs.readFileSync(0, "utf8"));
  if ("key" in m) { console.error("zip manifest must strip key"); process.exit(1); }
  if (m.description.length > 132) { console.error("description > 132 chars"); process.exit(1); }
  if (m.permissions.includes("nativeMessaging")) { console.error("unexpected nativeMessaging"); process.exit(1); }
'
echo "package-extension.test.sh passed"
