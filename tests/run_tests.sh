#!/bin/sh
# ErisScript language test runner.
# Each case is tests/cases/<name>.ers with a matching <name>.expected file
# holding the exact stdout the compiled program must produce.
# Cases run through the real `eris run` (compile to a native binary, link
# the runtime, execute) and their stdout is diffed against the expected
# file. The compiler and the runtime library are built first if missing.
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
ERIS="${ERIS:-compiler/target/debug/eris}"
if [ ! -x "$ERIS" ]; then
    (cd compiler && flock -w 1800 ~/workspace/.cargo-build.lock env CARGO_BUILD_JOBS=2 cargo build)
fi
if [ ! -f runtime/target/debug/liberis_runtime.a ]; then
    (cd runtime && flock -w 1800 ~/workspace/.cargo-build.lock env CARGO_BUILD_JOBS=2 cargo build)
fi
count=0
passed=0
for src in tests/cases/*.ers; do
    [ -e "$src" ] || continue
    count=$((count + 1))
    expected="${src%.ers}.expected"
    if out="$("$ERIS" run "$src" 2>/tmp/eris_test_err.txt)" && [ "$out" = "$(cat "$expected")" ]; then
        passed=$((passed + 1))
        echo "PASS $src"
    else
        echo "FAIL $src"
        cat /tmp/eris_test_err.txt >&2 || true
        echo "--- expected ---"
        cat "$expected"
        echo "--- actual ---"
        "$ERIS" run "$src" || true
    fi
done
# Check-only fixtures: sources that must pass `eris check` (they use
# async / Phase 7 library stubs, so they are not compiled to binaries).
for src in tests/fixtures/*.ers; do
    [ -e "$src" ] || continue
    count=$((count + 1))
    if "$ERIS" check "$src" 2>/tmp/eris_test_err.txt; then
        passed=$((passed + 1))
        echo "PASS $src (check)"
    else
        echo "FAIL $src (check)"
        cat /tmp/eris_test_err.txt >&2 || true
    fi
done
echo "language tests: $passed/$count passed"
[ "$passed" -eq "$count" ]
