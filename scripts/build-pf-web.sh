#!/bin/sh
# Builds the phone web app's link to the Mac (crates/pf-web) for browsers,
# into apps/desktop/src/pwa/pkg (not committed). Needs:
#   rustup target add wasm32-unknown-unknown
#   cargo install wasm-bindgen-cli --version <the wasm-bindgen in Cargo.lock>
#   a clang that targets wasm32 for ring's C code: the Android NDK's works
#   (Apple's doesn't); set CLANG to use another.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
if [ -z "${CLANG:-}" ]; then
  CLANG="$(ls -d "$HOME"/Library/Android/sdk/ndk/*/toolchains/llvm/prebuilt/*/bin/clang 2>/dev/null | tail -1 || true)"
fi
[ -x "${CLANG:-}" ] || { echo "no wasm32 clang: set CLANG" >&2; exit 1; }
bin="$(dirname "$CLANG")"
export CC_wasm32_unknown_unknown="$CLANG"
export AR_wasm32_unknown_unknown="$bin/llvm-ar"
cd "$root"
cargo build -p pf-web --target wasm32-unknown-unknown --profile wasm
wasm-bindgen --target web --out-dir apps/desktop/src/pwa/pkg \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm/pf_web.wasm"
