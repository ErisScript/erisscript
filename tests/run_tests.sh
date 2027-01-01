#!/usr/bin/env bash
# ErisScript language test runner (zero-Rust self-hosted compiler).
# Each case is tests/cases/<name>.ers with a matching <name>.expected file
# holding the exact stdout the compiled program must produce.
# Usage: ERIS=/path/to/eris bash tests/run_tests.sh [--cases-only]
set -euo pipefail
cd "$(dirname "$0")/.."

CASES_ONLY=0
for arg in "$@"; do
    case "$arg" in
        --cases-only) CASES_ONLY=1 ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 2
            ;;
    esac
done

ERIS="${ERIS:-eris}"
if ! command -v "$ERIS" >/dev/null 2>&1 && [ ! -x "$ERIS" ]; then
    echo "error: compiler binary not found: $ERIS (set ERIS=/path/to/eris)" >&2
    exit 1
fi
if [ -x "$ERIS" ]; then
    ERIS_ABS="$(cd "$(dirname "$ERIS")" && pwd)/$(basename "$ERIS")"
else
    ERIS_ABS="$(command -v "$ERIS")"
fi

export ERIS_RUNTIME="${ERIS_RUNTIME:-$PWD/selfhost/runtime/build/liberis_rt_self.a}"
export ERIS_STD_DIR="${ERIS_STD_DIR:-$PWD/std}"
if [ ! -f "$ERIS_RUNTIME" ]; then
    bash ./selfhost/runtime/build.sh "$ERIS_RUNTIME"
fi

TMP_DIR="$(mktemp -d /tmp/eris_tests.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

count=0
passed=0
for src in tests/cases/*.ers; do
    [ -e "$src" ] || continue
    count=$((count + 1))
    expected="${src%.ers}.expected"
    # Optional per-case link manifest: a sibling <name>.link file lists
    # extra native libraries (one per line) the case needs at link time,
    # e.g. std_sqlite.link contains "sqlite3" for std:sqlite.
    link_args=()
    if [ -f "${src%.ers}.link" ]; then
        while IFS= read -r lib; do
            # Strip a trailing CR: with core.autocrlf=true a Windows
            # checkout turns the manifest CRLF and read -r would keep
            # the CR, asking the linker for e.g. 'sqlite3\r.lib'.
            lib="${lib%$'\r'}"
            [ -n "$lib" ] && link_args+=("--link" "$lib")
        done < "${src%.ers}.link"
    fi
    if out="$("$ERIS_ABS" run "$src" "${link_args[@]}" 2>"$TMP_DIR/err.txt")" && [ "$out" = "$(cat "$expected")" ]; then
        passed=$((passed + 1))
        echo "PASS $src"
    else
        echo "FAIL $src"
        cat "$TMP_DIR/err.txt" >&2 || true
        echo "--- expected ---"
        cat "$expected"
        echo "--- actual ---"
        printf '%s\n' "${out:-}"
    fi
done

if [ "$CASES_ONLY" -eq 0 ]; then
    # Check-only fixtures: sources that must pass `eris check`.
    for src in tests/fixtures/*.ers; do
        [ -e "$src" ] || continue
        count=$((count + 1))
        if "$ERIS_ABS" check "$src" 2>"$TMP_DIR/err.txt"; then
            passed=$((passed + 1))
            echo "PASS $src (check)"
        else
            echo "FAIL $src (check)"
            cat "$TMP_DIR/err.txt" >&2 || true
        fi
    done

    # Error cases: tests/errors/<name>.<kind>.ers with a matching .expected holding stderr.
    err_count=0
    err_passed=0
    run_error_case() {
        kind="$1"
        src="$2"
        expected="${src%.ers}.expected"
        err_count=$((err_count + 1))
        status=0
        case "$kind" in
            check)    "$ERIS_ABS" check "$src" >/dev/null 2>"$TMP_DIR/err_case.txt" || status=$? ;;
            check-ja) "$ERIS_ABS" check --lang ja "$src" >/dev/null 2>"$TMP_DIR/err_case.txt" || status=$? ;;
            run)      "$ERIS_ABS" run "$src" >/dev/null 2>"$TMP_DIR/err_case.txt" || status=$? ;;
            run-ok)   "$ERIS_ABS" run "$src" >/dev/null 2>"$TMP_DIR/err_case.txt" || status=$? ;;
        esac
        pass=0
        if [ "$kind" = "run-ok" ]; then
            if [ "$status" -eq 0 ]; then pass=1; fi
        else
            if [ "$status" -ne 0 ]; then pass=1; fi
        fi
        if [ "$pass" -eq 1 ] && [ "$(cat "$TMP_DIR/err_case.txt")" = "$(cat "$expected")" ]; then
            err_passed=$((err_passed + 1))
            echo "PASS tests/errors/$src"
        else
            echo "FAIL tests/errors/$src (exit $status)"
            echo "--- expected ---"
            cat "$expected"
            echo "--- actual ---"
            cat "$TMP_DIR/err_case.txt"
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
            echo "error tests: $err_passed/$err_count passed" > "$TMP_DIR/err_summary.txt"
        )
        cat "$TMP_DIR/err_summary.txt"
        err_line="$(cat "$TMP_DIR/err_summary.txt")"
        err_passed="${err_line#error tests: }"
        err_passed="${err_passed%%/*}"
        err_count="${err_line#error tests: }"
        err_count="${err_count#*/}"
        err_count="${err_count%% *}"
        count=$((count + err_count))
        passed=$((passed + err_passed))
    fi
fi

echo "language tests: $passed/$count passed"
[ "$passed" -eq "$count" ]
