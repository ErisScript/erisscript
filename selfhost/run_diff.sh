#!/usr/bin/env bash
# Phase 11 Stage 1 differential harness: Rust lexer vs the
# ErisScript port (selfhost/lexer.ers + selfhost/diag.ers).
#
# Runs both lexers over a corpus and compares the canonical token
# dumps byte-for-byte (token kind + span + payload, and for errors:
# code, span, args, stored message, en/ja catalog message and help,
# and the rich rendering in both languages). See
# compiler/crates/eris-lexer/examples/lexdump.rs for the format.
#
# Corpus: every *.ers file in the repository (tests, std, examples,
# bench, scripts, selfhost itself) plus the targeted edge sources
# under selfhost/edge/. Files under selfhost/edge/rust-crash/ are
# inputs on which the RUST dump tool itself fails — only the
# invalid-UTF-8 input remains there (read_to_string rejects it;
# the lexer's input contract is a string). The unknown-multi-byte-
# escape inputs that used to sit there (the Rust lexer panicked on
# a mid-char byte index) moved to the normal edge corpus once the
# lexer was fixed; they now compare byte-for-byte like the rest.
#
# The ErisScript dump driver is built in DEBUG mode (plain
# `eris build`). History: it used to be built with --release
# because stage0's DEBUG builds mis-ran this program (a stage0
# ownership defect — repeated catalog renders in a debug-built
# binary corrupted heap state; release builds ran the identical
# source correctly). That defect is fixed at the root in eris-mir
# (return-with-aliasing-conversion released the returned heap
# reference; method-call result types on nullable receivers fell
# back to a span-keyed map that collides across chained calls),
# so the harness deliberately exercises the default debug mode.
#
# Usage: selfhost/run_diff.sh [workdir]
# Exit code: 0 when every corpus file matches (rust-crash files
# aside), 1 otherwise.

set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="${1:-$HOME/workspace/eris-stage1/diff}"
mkdir -p "$WORK"
export PATH="$HOME/.cargo/bin:$PATH"

ERIS="$ROOT/compiler/target/debug/eris"
RUST_LEXDUMP="$ROOT/compiler/target/debug/examples/lexdump"
ERIS_LEXDUMP="$WORK/lexdump_eris"

# --- Build the Rust dump tool (adds no lexer behavior) -------------
if [ ! -x "$RUST_LEXDUMP" ]; then
  (cd "$ROOT/compiler" && flock -w 1800 "$HOME/workspace/.cargo-build.lock" \
    env CARGO_BUILD_JOBS=2 cargo build -p eris-lexer --example lexdump) || exit 1
fi
# --- Build the ported dump driver (debug; see header) --------------
if [ ! -x "$ERIS" ]; then
  (cd "$ROOT/compiler" && flock -w 1800 "$HOME/workspace/.cargo-build.lock" \
    env CARGO_BUILD_JOBS=2 cargo build) || exit 1
fi
(cd "$ROOT" && "$ERIS" build selfhost/lexdump_main.ers -o "$ERIS_LEXDUMP") || exit 1

pass=0; fail=0; eris_crash=0; rust_crash=0; expected_crash=0
failed_files=""

run_one() {
  local file="$1" display="$2" expect_crash="$3"
  local rout="$WORK/rust.out" eout="$WORK/eris.out"
  "$RUST_LEXDUMP" "$file" "$display" > "$rout" 2>/dev/null
  local rex=$?
  if [ $rex -ne 0 ]; then
    if [ "$expect_crash" = "1" ]; then
      expected_crash=$((expected_crash+1))
    else
      rust_crash=$((rust_crash+1)); failed_files="$failed_files RUST-CRASH:$display"
    fi
    return
  fi
  if [ "$expect_crash" = "1" ]; then
    fail=$((fail+1)); failed_files="$failed_files EXPECTED-CRASH-BUT-RUST-OK:$display"
    return
  fi
  "$ERIS_LEXDUMP" "$file" "$display" > "$eout" 2>/dev/null
  local eex=$?
  if [ $eex -ne 0 ]; then
    eris_crash=$((eris_crash+1)); failed_files="$failed_files ERIS-CRASH:$display"
    return
  fi
  if cmp -s "$rout" "$eout"; then
    pass=$((pass+1))
  else
    fail=$((fail+1)); failed_files="$failed_files DIFF:$display"
    echo "--- first diff lines for $display"
    diff "$rout" "$eout" | head -6
  fi
}

# Main corpus: every .ers in the repo except the rust-crash set.
while IFS= read -r f; do
  rel="${f#$ROOT/}"
  run_one "$f" "$rel" 0
done < <(find "$ROOT" -name '*.ers' \
           -not -path '*/compiler/target/*' \
           -not -path '*/edge/rust-crash/*' | sort)

# Expected-crash set.
while IFS= read -r f; do
  rel="${f#$ROOT/}"
  run_one "$f" "$rel" 1
done < <(find "$ROOT/selfhost/edge/rust-crash" -name '*.ers' | sort)

total=$((pass+fail+eris_crash+rust_crash+expected_crash))
echo "=================================================="
echo "corpus: $total files"
echo "PASS: $pass  DIFF: $fail  ERIS-CRASH: $eris_crash  RUST-CRASH(unexpected): $rust_crash  RUST-CRASH(expected): $expected_crash"
if [ -n "$failed_files" ]; then
  echo "failures:$failed_files"
fi
[ "$fail" -eq 0 ] && [ "$eris_crash" -eq 0 ] && [ "$rust_crash" -eq 0 ]
