#!/usr/bin/env bash
# Phase 11 Stage 2 differential harness: Rust parser vs the
# ErisScript port (selfhost/parser.ers, on the Stage 1 lexer).
#
# Runs both parsers over a corpus and compares the canonical AST
# dumps byte-for-byte (S-expression form, span-annotated; on parse
# failure the error list: code, span, args, stored message, en/ja
# catalog message and help, note, and the rich rendering in both
# languages). See compiler/crates/eris-parser/examples/astdump.rs
# for the format.
#
# Corpus: every *.ers file in the repository (tests, std, examples,
# bench, scripts, selfhost itself) plus the targeted parser edge
# sources under selfhost/edge-parser/. Files under
# selfhost/edge/rust-crash/ are inputs on which the RUST dump tool
# itself fails (read_to_string on invalid UTF-8) — they are
# expected to classify RUST-CRASH and are not divergences.
#
# Both dump drivers are built in DEBUG mode (plain `eris build` /
# cargo default), like the Stage 1 harness.
#
# NOTE (stage0 span-collision hazard): stage0's checker keys
# expr_types by span.start alone and module spans are not rebased
# when the CLI merges modules, so expressions in different merged
# modules at the same byte offset collide. selfhost/parser.ers and
# selfhost/astdump_main.ers carry load-bearing header padding that
# pushes their expression offsets past the other merged modules'
# ranges; if a build of the driver fails inside lexer.ers/diag.ers
# with an impossible type error, check the padding notes in those
# files before suspecting the port.
#
# Usage: selfhost/run_astdiff.sh [workdir]
# Exit code: 0 when every corpus file matches (rust-crash files
# aside), 1 otherwise.

set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="${1:-$HOME/workspace/eris-stage2/diff}"
mkdir -p "$WORK"
export PATH="$HOME/.cargo/bin:$PATH"

ERIS="$ROOT/compiler/target/debug/eris"
RUST_ASTDUMP="$ROOT/compiler/target/debug/examples/astdump"
ERIS_ASTDUMP="$WORK/astdump_eris"

# --- Build the Rust dump tool (adds no parser behavior) -------------
if [ ! -x "$RUST_ASTDUMP" ]; then
  (cd "$ROOT/compiler" && flock -w 1800 "$HOME/workspace/.cargo-build.lock" \
    env CARGO_BUILD_JOBS=2 cargo build -p eris-parser --example astdump) || exit 1
fi
# --- Build the ported dump driver (debug) ---------------------------
if [ ! -x "$ERIS" ]; then
  (cd "$ROOT/compiler" && flock -w 1800 "$HOME/workspace/.cargo-build.lock" \
    env CARGO_BUILD_JOBS=2 cargo build) || exit 1
fi
(cd "$ROOT" && "$ERIS" build selfhost/astdump_main.ers -o "$ERIS_ASTDUMP") || exit 1

pass=0; fail=0; eris_crash=0; rust_crash=0; expected_crash=0
failed_files=""

run_one() {
  local file="$1" display="$2" expect_crash="$3"
  local rout="$WORK/rust.out" eout="$WORK/eris.out"
  "$RUST_ASTDUMP" "$file" "$display" > "$rout" 2>/dev/null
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
  "$ERIS_ASTDUMP" "$file" "$display" > "$eout" 2>/dev/null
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
