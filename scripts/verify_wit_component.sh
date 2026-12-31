#!/usr/bin/env bash
set -euo pipefail

# Verify ErisScript Wasm Component Model (WIT) support end-to-end (zero Rust required).
ERIS_BIN="${ERIS:-./eris_stage2}"
TMP_DIR="$(mktemp -d /tmp/eris_wit_verify.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

cat > "$TMP_DIR/demo.wit" <<'EOF'
package eris:demo@0.1.0;

interface math {
    record pair {
        a: s32,
        b: s32,
    }
    enum op {
        add,
        sub,
    }
    compute: func(p: pair, o: op) -> s32;
}

interface types {
    variant msg {
        empty,
        text(string),
    }
    flags perms {
        read,
        write,
    }
}

world demo {
    use types.{msg, perms};
    import math;
    resource logger {
        write-line: func(text: string);
    }
    import host-log: func(line: string);
    export greet: func(name: string) -> string;
    export calc: func(a: s32, b: s32) -> s32;
}
EOF

echo "[1/3] eris wit --check and binding generation"
"$ERIS_BIN" wit "$TMP_DIR/demo.wit" --world demo --check
"$ERIS_BIN" wit "$TMP_DIR/demo.wit" --world demo -o "$TMP_DIR/demo_wit.ers"

echo "[2/3] standalone wasm32-wasip2 component build (no --wit)"
cat > "$TMP_DIR/standalone.ers" <<'EOF'
export function add(a: int32, b: int32): int32 {
  return a + b;
}
export function mul(a: int32, b: int32): int32 {
  return a * b;
}
EOF
"$ERIS_BIN" build "$TMP_DIR/standalone.ers" --target wasm32-wasip2 --release -o "$TMP_DIR/standalone.wasm"
HDR="$(od -An -tx1 -N8 "$TMP_DIR/standalone.wasm" | tr -d ' \n')"
if [ "$HDR" != "0061736d0d000100" ]; then
  echo "FAIL: standalone.wasm header=$HDR (expected 0061736d0d000100)"
  exit 1
fi
echo "OK standalone.wasm header=$HDR"

echo "[3/3] full WIT world component build (with zed:api-version custom section)"
cat > "$TMP_DIR/demo.ers" <<'EOF'
import { cabiReadString, cabiWriteString, cabiRetArea, cabiCopyString, cabiStringByteLen } from "std:wasm";
import { witOff, wit_imp_math__compute, wit_imp_root__host_log, wit_imp_root__method_logger__write_line } from "./demo_wit.ers";

export function greet(namePtr: int32, nameLen: int32): int32 {
  const name = cabiReadString(namePtr, nameLen);
  const line = `hello, ${name}`;
  wit_imp_root__host_log(cabiCopyString(line), cabiStringByteLen(line));
  const ret = cabiRetArea();
  cabiWriteString(line, ret, witOff(ret, 4));
  return ret;
}

export function calc(a: int32, b: int32): int32 {
  return wit_imp_math__compute(a, b, 0);
}
EOF
"$ERIS_BIN" build "$TMP_DIR/demo.ers" --target wasm32-wasip2 --wit "$TMP_DIR/demo.wit" --world demo --zed-api-version 0.7.0 --release -o "$TMP_DIR/demo.wasm"
python3 - "$TMP_DIR/demo.wasm" <<'PY'
import sys
data = open(sys.argv[1], "rb").read()
assert data[:8] == bytes.fromhex("0061736d0d000100"), f"bad component header: {data[:8].hex()}"
needle = b"\x0fzed:api-version\x00\x00\x00\x07\x00\x00"
assert needle in data, "missing zed:api-version 0.7.0 custom section"
print(f"OK demo.wasm component ({len(data)} bytes), header=0061736d0d000100, zed:api-version=0.7.0")
PY
echo "ALL WIT/COMPONENT CHECKS PASSED"
