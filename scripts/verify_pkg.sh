#!/bin/bash
# Self-hosted package tooling verification script.
# Tests `eris build`, `eris pkg resolve`, `eris cache status`, and lockfile creation
# using the self-hosted compiler (${ERIS:-eris}).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ERIS="${ERIS:-eris}"
WORK="$(mktemp -d)"
export ERIS_HOME="$WORK/eris-home"
export ERIS_STD_DIR="${ERIS_STD_DIR:-$ROOT/std}"
export ERIS_RUNTIME="${ERIS_RUNTIME:-$ROOT/selfhost/runtime/build/liberis_rt_self.a}"
trap 'rm -rf "$WORK"' EXIT

fail() { echo "FAIL: $1" >&2; exit 1; }

echo "== 1. create scratch workspace with shared path dependency =="
mkdir -p "$WORK/greeter/src" "$WORK/app-a/src" "$WORK/app-b/src"

cat > "$WORK/greeter/eris.toml" <<'EOF'
[package]
name = "greeter"
version = "0.1.0"
entry = "src/lib.ers"
EOF
cat > "$WORK/greeter/src/lib.ers" <<'EOF'
export function hello(who: string): string {
  return `hello, ${who}!`;
}
EOF

cat > "$WORK/app-a/eris.toml" <<'EOF'
[package]
name = "app-a"
version = "0.1.0"
entry = "src/main.ers"

[dependencies]
greeter = { path = "../greeter" }
EOF
cat > "$WORK/app-a/src/main.ers" <<'EOF'
import { hello } from "greeter";
console.log(hello("app a"));
EOF

cat > "$WORK/app-b/eris.toml" <<'EOF'
[package]
name = "app-b"
version = "0.1.0"
entry = "src/main.ers"

[dependencies]
greeter = { path = "../greeter" }
EOF
cat > "$WORK/app-b/src/main.ers" <<'EOF'
import { hello } from "greeter";
console.log(hello("app b"));
EOF

echo "== 2. resolve and build app-a & app-b =="
"$ERIS" pkg resolve "$WORK/app-a"
"$ERIS" pkg resolve "$WORK/app-b"
[ -f "$WORK/app-a/eris.lock" ] || fail "missing app-a/eris.lock"
[ -f "$WORK/app-b/eris.lock" ] || fail "missing app-b/eris.lock"

"$ERIS" build "$WORK/app-a/src/main.ers" -o "$WORK/app-a/app-a" || fail "app-a build"
OUT_A="$("$WORK/app-a/app-a")"
[ "$OUT_A" = "hello, app a!" ] || fail "app-a output: $OUT_A"
echo "app A OK: $OUT_A"

"$ERIS" build "$WORK/app-b/src/main.ers" -o "$WORK/app-b/app-b" || fail "app-b build"
OUT_B="$("$WORK/app-b/app-b")"
[ "$OUT_B" = "hello, app b!" ] || fail "app-b output: $OUT_B"
echo "app B OK: $OUT_B"

echo "== 3. lockfile & no vendored copies =="
if find "$WORK/app-a" "$WORK/app-b" -name "lib.ers" | grep -q .; then
  fail "project directory contains a vendored copy of the dependency"
fi
echo "lockfile OK; no vendored copies"

echo "== 4. build cache reuse & cache status =="
[ -d "$ERIS_HOME/build-cache" ] || fail "missing build-cache directory"
"$ERIS" build "$WORK/app-a/src/main.ers" -o "$WORK/app-a/app-a-2" || fail "app-a cached rebuild"
OUT_A2="$("$WORK/app-a/app-a-2")"
[ "$OUT_A2" = "hello, app a!" ] || fail "app-a cached output: $OUT_A2"
"$ERIS" cache status
"$ERIS" cache clear
[ ! -d "$ERIS_HOME/build-cache" ] || fail "build-cache not cleared"

echo "PKG OK"
