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
python3 - "$TMP_DIR/demo.wasm" <<'PY'
import sys

def leb(b, p):
    r = 0; s = 0
    while True:
        x = b[p]; p += 1
        r |= (x & 0x7f) << s
        if not (x & 0x80):
            break
        s += 7
    return r, p

def name(b, p):
    n, p = leb(b, p)
    return b[p:p+n].decode(), p + n

def ext_name(b, p):
    tag = b[p]; p += 1
    assert tag != 0x02, "unsupported extern name options"
    return name(b, p)

def kind(b, q):
    b1 = b[q]; q += 1
    b2 = None
    if b1 == 0x00:
        b2 = b[q]; q += 1
    return b1, b2, q

def typeref(b, q, b1, b2):
    if b1 == 0x01:        # func -> type index
        _, q = leb(b, q)
    elif b1 == 0x02:      # value -> valtype
        q += 1
    elif b1 == 0x03:      # type -> bound (0x00 eq + idx | 0x01 sub resource)
        bound = b[q]; q += 1
        if bound == 0x00:
            _, q = leb(b, q)
    elif b1 in (0x04, 0x05):  # component / instance -> type index
        _, q = leb(b, q)
    elif b1 == 0x00 and b2 == 0x11:  # core module
        _, q = leb(b, q)
    return q

def canon_opts(b, q):
    nopt, q = leb(b, q)
    for _ in range(nopt):
        t = b[q]; q += 1
        if t in (0x03, 0x04, 0x05, 0x06):
            _, q = leb(b, q)
    return q

# Component func index space bookkeeping: imports and exports of functions and
# canon lifts each occupy a new function index. An exported function must
# reference the lift index assigned by that space, not just the lift ordinal.
b = open(sys.argv[1], "rb").read()
assert b[:8] == bytes.fromhex("0061736d0d000100")
p = 8
nfunc = 0
last_lift = -1
func_exports = 0
while p < len(b):
    sid = b[p]; p += 1
    sz, p = leb(b, p)
    end = p + sz
    q = p
    if sid == 6:    # alias
        cnt, q = leb(b, q)
        for _ in range(cnt):
            b1, b2, q = kind(b, q)
            tag = b[q]; q += 1
            if tag in (0x00, 0x01):
                _, q = leb(b, q)
                _, q = name(b, q)
                if tag == 0x00 and b1 == 0x01:
                    nfunc += 1
            else:
                _, q = leb(b, q)
                _, q = leb(b, q)
    elif sid == 8:  # canon
        cnt, q = leb(b, q)
        for _ in range(cnt):
            op = b[q]; q += 1
            if op == 0x00:          # lift
                sub = b[q]; q += 1
                assert sub == 0x00
                _, q = leb(b, q)
                q = canon_opts(b, q)
                _, q = leb(b, q)
                last_lift = nfunc
                nfunc += 1
            elif op == 0x01:        # lower
                sub = b[q]; q += 1
                assert sub == 0x00
                _, q = leb(b, q)
                q = canon_opts(b, q)
            elif op in (0x02, 0x03, 0x04):  # resource.new/drop/rep
                _, q = leb(b, q)
            else:
                raise AssertionError(f"unexpected canon op {op:#x}")
    elif sid == 10:  # import
        cnt, q = leb(b, q)
        for _ in range(cnt):
            _, q = ext_name(b, q)
            b1, b2, q = kind(b, q)
            q = typeref(b, q, b1, b2)
            if b1 == 0x01:
                nfunc += 1
    elif sid == 11:  # export
        cnt, q = leb(b, q)
        for _ in range(cnt):
            _, q = ext_name(b, q)
            b1, b2, q = kind(b, q)
            idx, q = leb(b, q)
            asc = b[q]; q += 1
            if asc == 0x01:
                k1, k2, q = kind(b, q)
                q = typeref(b, q, k1, k2)
            if b1 == 0x01:
                assert idx == last_lift, (
                    f"func export index {idx} != last lift {last_lift} "
                    "(lifted func indices shifted by prior exports)"
                )
                func_exports += 1
                nfunc += 1  # exported func occupies a new func index
    if sid in (6, 8, 10, 11):
        assert q == end, f"section {sid} trailing bytes: parsed {q-p} of {sz}"
    p = end
assert func_exports > 0, "no exported functions found"
print(f"OK demo.wasm export func indices match lifted funcs ({func_exports} exports)")
PY
echo "ALL WIT/COMPONENT CHECKS PASSED"
