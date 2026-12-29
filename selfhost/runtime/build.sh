#!/usr/bin/env bash
set -euo pipefail

# Build the self-hosted C ABI runtime archive (zero Rust dependency).
# Usage: ./selfhost/runtime/build.sh [output_archive]
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_ARCHIVE="${1:-$SCRIPT_DIR/build/liberis_rt_self.a}"
OUT_DIR="$(dirname "$OUT_ARCHIVE")"
mkdir -p "$OUT_DIR"

TMP_SYNC="$(mktemp /tmp/eris_sync_shim.XXXXXX.o)"
TMP_ABI="$(mktemp /tmp/eris_rt_abi.XXXXXX.o)"
TMP_OS="$(mktemp /tmp/eris_rt_os.XXXXXX.o)"
TMP_WASM="$(mktemp /tmp/eris_wasm_host.XXXXXX.o)"
TMP_NET="$(mktemp /tmp/eris_rt_net.XXXXXX.o)"
trap 'rm -f "$TMP_SYNC" "$TMP_ABI" "$TMP_OS" "$TMP_WASM" "$TMP_NET"' EXIT

CC="${CC:-cc}"
CFLAGS="${CFLAGS:--O3 -Wall}"

"$CC" $CFLAGS -c "$SCRIPT_DIR/sync_shim.c" -o "$TMP_SYNC"
"$CC" $CFLAGS -c "$SCRIPT_DIR/rt_abi.c" -o "$TMP_ABI"
"$CC" $CFLAGS -c "$SCRIPT_DIR/rt_os.c" -o "$TMP_OS"
"$CC" $CFLAGS -c "$SCRIPT_DIR/wasm_host.c" -o "$TMP_WASM"
"$CC" $CFLAGS -c "$SCRIPT_DIR/rt_net.c" -o "$TMP_NET"
rm -f "$OUT_ARCHIVE"
ar rcs "$OUT_ARCHIVE" "$TMP_SYNC" "$TMP_ABI" "$TMP_OS" "$TMP_WASM" "$TMP_NET"
echo "Built $OUT_ARCHIVE"
