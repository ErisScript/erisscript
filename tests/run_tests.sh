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
# Error cases (SPEC §7.5): tests/errors/<name>.<kind>.ers with a
# matching .expected holding the exact stderr.
#   <name>.check.ers     -> `eris check` must fail; stderr is compared
#   <name>.check-ja.ers  -> `eris check --lang ja` must fail; ditto
#   <name>.run.ers       -> `eris run` must fail; stderr is compared
#   <name>.run-ok.ers    -> `eris run` must succeed; stderr is compared
# Cases run from inside tests/errors so diagnostics name the bare
# file (no directory prefix), keeping the expected files stable.
ERIS_ABS="$(cd "$(dirname "$ERIS")" && pwd)/$(basename "$ERIS")"
err_count=0
err_passed=0
run_error_case() {
    kind="$1"
    src="$2"
    expected="${src%.ers}.expected"
    err_count=$((err_count + 1))
    status=0
    case "$kind" in
        check)    "$ERIS_ABS" check "$src" >/dev/null 2>/tmp/eris_err_case.txt || status=$? ;;
        check-ja) "$ERIS_ABS" check --lang ja "$src" >/dev/null 2>/tmp/eris_err_case.txt || status=$? ;;
        run)      "$ERIS_ABS" run "$src" >/dev/null 2>/tmp/eris_err_case.txt || status=$? ;;
        run-ok)   "$ERIS_ABS" run "$src" >/dev/null 2>/tmp/eris_err_case.txt || status=$? ;;
    esac
    pass=0
    if [ "$kind" = "run-ok" ]; then
        if [ "$status" -eq 0 ]; then pass=1; fi
    else
        if [ "$status" -ne 0 ]; then pass=1; fi
    fi
    if [ "$pass" -eq 1 ] && [ "$(cat /tmp/eris_err_case.txt)" = "$(cat "$expected")" ]; then
        err_passed=$((err_passed + 1))
        echo "PASS tests/errors/$src"
    else
        echo "FAIL tests/errors/$src (exit $status)"
        echo "--- expected ---"
        cat "$expected"
        echo "--- actual ---"
        cat /tmp/eris_err_case.txt
    fi
}
if [ -d tests/errors ]; then
    (
        cd tests/errors
        for src in *.check.ers; do
            [ -e "$src" ] || continue
            run_error_case check "$src"
        done
        for src in *.check-ja.ers; do
            [ -e "$src" ] || continue
            run_error_case check-ja "$src"
        done
        for src in *.run.ers; do
            [ -e "$src" ] || continue
            run_error_case run "$src"
        done
        for src in *.run-ok.ers; do
            [ -e "$src" ] || continue
            run_error_case run-ok "$src"
        done
        echo "error tests: $err_passed/$err_count passed" > /tmp/eris_err_summary.txt
    )
    cat /tmp/eris_err_summary.txt
    err_line="$(cat /tmp/eris_err_summary.txt)"
    err_passed="${err_line#error tests: }"
    err_passed="${err_passed%%/*}"
    err_count="${err_line#error tests: }"
    err_count="${err_count#*/}"
    err_count="${err_count%% *}"
    count=$((count + err_count))
    passed=$((passed + err_passed))
fi
echo "language tests: $passed/$count passed"
[ "$passed" -eq "$count" ]
