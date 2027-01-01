#!/usr/bin/env bash
set -euo pipefail

ERIS_BIN="${ERIS:-eris}"
OUT="${1:-extension.wasm}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Refresh WIT bindings (documents the core signatures lib.ers must implement).
"$ERIS_BIN" wit "$SCRIPT_DIR/wit" --world extension -o "$SCRIPT_DIR/src/wit_bindings.ers"

# Build as a Wasm Component with the zed:api-version 0.7.0 custom section
# (supported by Zed stable/preview: wasm API range 0.0.1..=0.7.0).
"$ERIS_BIN" build "$SCRIPT_DIR/src/lib.ers" \
  --target wasm32-wasip2 \
  --wit "$SCRIPT_DIR/wit" \
  --world extension \
  --zed-api-version 0.7.0 \
  --release \
  -o "$SCRIPT_DIR/$OUT"
echo "Built $SCRIPT_DIR/$OUT"
