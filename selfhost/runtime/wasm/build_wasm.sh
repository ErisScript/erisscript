#!/usr/bin/env bash
set -euo pipefail

# Build freestanding browser WebAssembly runtime archive (wasm32-unknown-unknown, no WASI).
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_ARCHIVE="${1:-$SCRIPT_DIR/build/liberis_rt_wasm.a}"
OUT_DIR="$(dirname "$OUT_ARCHIVE")"
mkdir -p "$OUT_DIR"

CLANG="${CLANG:-}"
if [ -z "$CLANG" ]; then
  if command -v clang-18 >/dev/null 2>&1; then
    CLANG="clang-18"
  else
    CLANG="clang"
  fi
fi

AR="${AR:-}"
if [ -z "$AR" ]; then
  if command -v llvm-ar-18 >/dev/null 2>&1; then
    AR="llvm-ar-18"
  elif command -v llvm-ar >/dev/null 2>&1; then
    AR="llvm-ar"
  else
    AR="ar"
  fi
fi

COMP_ARCHIVE="${2:-$OUT_DIR/liberis_rt_wasm_component.a}"
TMP_OBJ="$(mktemp /tmp/eris_rt_wasm.XXXXXX.o)"
TMP_COMP_OBJ="$(mktemp /tmp/eris_rt_wasm_comp.XXXXXX.o)"
trap 'rm -f "$TMP_OBJ" "$TMP_COMP_OBJ"' EXIT

"$CLANG" --target=wasm32-unknown-unknown -nostdlib -O2 -Wall -Wextra -fno-builtin -c "$SCRIPT_DIR/rt_wasm.c" -o "$TMP_OBJ"
rm -f "$OUT_ARCHIVE"
"$AR" rcs "$OUT_ARCHIVE" "$TMP_OBJ"
echo "Built $OUT_ARCHIVE"

"$CLANG" --target=wasm32-unknown-unknown -nostdlib -O2 -Wall -Wextra -fno-builtin -DERIS_WASM_COMPONENT=1 -c "$SCRIPT_DIR/rt_wasm.c" -o "$TMP_COMP_OBJ"
rm -f "$COMP_ARCHIVE"
"$AR" rcs "$COMP_ARCHIVE" "$TMP_COMP_OBJ"
echo "Built $COMP_ARCHIVE"
