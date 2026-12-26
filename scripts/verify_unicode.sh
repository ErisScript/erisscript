#!/bin/sh
# Phase 11 (gap A-3) differential verification of the Unicode
# character classification tables:
#
#   1. The table generator (runtime/gen_unicode_tables.rs) is
#      compiled with this machine's Rust toolchain and re-run: the
#      committed runtime/src/unicode_tables.rs must match its
#      output exactly, so a toolchain Unicode update fails loudly
#      here instead of silently changing identifier acceptance.
#   2. tests/unicode_diff.ers walks every code point through the
#      compiled ErisScript classification (String.fromCodePoint +
#      char32.isAlphabetic / isAlphanumeric) and prints its range
#      list; it must be byte-identical to the generator's ground
#      truth, which comes straight from Rust's
#      char::is_alphabetic / char::is_alphanumeric.
#
# Scratch state lives in $ERIS_UNICODE_WORK (default
# ~/workspace/eris-unicode-verify), never /tmp.
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
WORK="${ERIS_UNICODE_WORK:-$HOME/workspace/eris-unicode-verify}"
mkdir -p "$WORK"

rustc -O runtime/gen_unicode_tables.rs -o "$WORK/gen_unicode_tables"
"$WORK/gen_unicode_tables" "$WORK/tables.rs" "$WORK/truth.txt"
diff -u runtime/src/unicode_tables.rs "$WORK/tables.rs" > "$WORK/tables.diff" || {
    echo "FAIL: runtime/src/unicode_tables.rs does not match this toolchain;" >&2
    echo "regenerate it with runtime/gen_unicode_tables.rs (see its header)." >&2
    cat "$WORK/tables.diff" >&2
    exit 1
}
echo "unicode tables match the local Rust toolchain"

ERIS="${ERIS:-compiler/target/debug/eris}"
if [ ! -x "$ERIS" ]; then
    (cd compiler && flock -w 1800 ~/workspace/.cargo-build.lock env CARGO_BUILD_JOBS=2 cargo build)
fi
if [ ! -f runtime/target/debug/liberis_runtime.a ]; then
    (cd runtime && flock -w 1800 ~/workspace/.cargo-build.lock env CARGO_BUILD_JOBS=2 cargo build)
fi

"$ERIS" run tests/unicode_diff.ers > "$WORK/diff_out.txt"
diff -u "$WORK/truth.txt" "$WORK/diff_out.txt" > "$WORK/diff.diff" || {
    echo "FAIL: ErisScript classification differs from Rust's predicates:" >&2
    cat "$WORK/diff.diff" >&2
    exit 1
}
lines="$(wc -l < "$WORK/truth.txt")"
echo "unicode differential: OK ($lines range lines, byte-identical)"
