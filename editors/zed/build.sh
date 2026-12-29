#!/usr/bin/env bash
set -euo pipefail

ERIS_BIN="${ERIS:-eris}"
OUT="${1:-extension.wasm}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

"$ERIS_BIN" build "$SCRIPT_DIR/src/lib.ers" --target wasm32 --release -o "$SCRIPT_DIR/$OUT"
echo "Built $SCRIPT_DIR/$OUT"
