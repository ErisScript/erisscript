#!/bin/sh
# ErisScript language test runner.
# Each case is tests/cases/<name>.ers with a matching <name>.expected file
# holding the exact stdout the compiled program must produce.
# Phase 0: the harness runs; cases arrive with Phase 4 (codegen v0.1).
set -eu
cd "$(dirname "$0")/.."
ERIS="${ERIS:-compiler/target/debug/eris}"
count=0
passed=0
for src in tests/cases/*.ers; do
    [ -e "$src" ] || continue
    count=$((count + 1))
    expected="${src%.ers}.expected"
    out="$("$ERIS" run "$src")"
    if [ "$out" = "$(cat "$expected")" ]; then
        passed=$((passed + 1))
        echo "PASS $src"
    else
        echo "FAIL $src"
    fi
done
echo "language tests: $passed/$count passed"
