#!/usr/bin/env bash
# Phase 11 Stage 4 differential harness: Rust pipeline vs the
# ErisScript port (selfhost/mir_lower.ers + mir_async_lower.ers +
# mir_rc_opt.ers, on the Stage 1-3 ports).
#
# Runs both pipelines over a corpus and compares the canonical MIR
# dumps byte-for-byte: parse failures print the same `ERRORS <n>`
# block as the earlier harnesses, check failures print
# `CHECKERRORS <n>` plus the same canonical error lines (the real
# pipeline never lowers a program with check errors), lowering
# failures print `MIRERRORS <n>` plus canonical error lines, and
# successes print `MirProgram::dump()` verbatim.
#
# DIFFERENTIAL BOUNDARY (MIR_MODE):
# - `raw` (default): the dump is the RAW lowerer output (Rust
#   `lower_program_raw`) — the Stage 4b boundary.
# - `full`: the dump is the FULL pipeline output (Rust
#   `lower_program`: raw + mark_shared + async transform + rc_opt)
#   — the same text `eris build --dump-mir` prints, and the
#   Stages 4c/4d gate.
#
# Corpus: every *.ers file in the repository (tests, std, examples,
# bench, scripts, selfhost itself), which includes the lexer edge
# corpus (selfhost/edge/), the parser edge corpus
# (selfhost/edge-parser/), the checker edge corpus
# (selfhost/edge-check/) and the error suite (tests/errors/).
# Files under selfhost/edge/rust-crash/ are inputs on which the
# RUST dump tool itself fails (read_to_string on invalid UTF-8) —
# they are expected to classify RUST-CRASH and are not divergences.
# LIST=<file> restricts the main corpus to the absolute paths in
# <file> (one per line) — used to shard a full run across parallel
# harness instances with separate workdirs.
#
# The Eris driver is built in RELEASE mode (`eris build --release`),
# like the Stage 1-3 harnesses. The Rust dump tool is a normal
# debug cargo build. Both binaries are REBUILT (incrementally) on
# every run unless prebuilt paths are given via RUST_MIRDUMP_BIN /
# ERIS_MIRDUMP_BIN: a stale dump binary once produced a false
# green, so the build steps verify freshness and print mtimes.
#
# TIMEOUT (seconds per file per side, default 1800): the giant
# selfhost modules need far more than the old 300 s on this VM;
# a timeout classifies as a crash on that side — read it as
# "too slow here", not as a divergence.
#
# NOTE (stage0 span-collision hazard): stage0's checker keys
# expr_types by span.start alone and module spans are not rebased
# when the CLI merges modules, so expressions in different merged
# modules at the same byte offset collide. The selfhost modules
# carry load-bearing header padding that pushes their expression
# offsets past the other merged modules' ranges; if a build of the
# driver fails inside another module with an impossible type error,
# check the padding notes in those files before suspecting the port.
#
# Usage: [MIR_MODE=raw|full] [TIMEOUT=1800] [LIST=<file>]
#        selfhost/run_mirdiff.sh [workdir]
# Exit code: 0 when every corpus file matches (rust-crash files
# aside), 1 otherwise.

set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="${1:-$HOME/workspace/eris-stage4/diff}"
mkdir -p "$WORK"
export PATH="$HOME/.cargo/bin:$PATH"

MODE="${MIR_MODE:-raw}"
TIMEOUT="${TIMEOUT:-1800}"
ERIS="$ROOT/compiler/target/debug/eris"
RUST_MIRDUMP="${RUST_MIRDUMP_BIN:-$ROOT/compiler/target/debug/examples/mirdump}"
ERIS_MIRDUMP="${ERIS_MIRDUMP_BIN:-$WORK/mirdump_eris}"

# --- Build the Rust dump tool (adds no MIR behavior) ----------------
if [ -z "${RUST_MIRDUMP_BIN:-}" ]; then
  (cd "$ROOT/compiler" && flock -w 1800 "$HOME/workspace/.cargo-build.lock" \
    env CARGO_BUILD_JOBS=2 cargo build -p eris-mir --example mirdump) || exit 1
fi
# --- Build the ported dump driver (release) -------------------------
if [ -z "${ERIS_MIRDUMP_BIN:-}" ]; then
  (cd "$ROOT/compiler" && flock -w 1800 "$HOME/workspace/.cargo-build.lock" \
    env CARGO_BUILD_JOBS=2 cargo build) || exit 1
  (cd "$ROOT" && "$ERIS" build --release selfhost/mirdump_main.ers -o "$ERIS_MIRDUMP") || exit 1
fi
echo "mode: $MODE  timeout: ${TIMEOUT}s"
stat -c 'rust mirdump: %y %n' "$RUST_MIRDUMP"
stat -c 'eris mirdump: %y %n' "$ERIS_MIRDUMP"

pass=0; fail=0; eris_crash=0; rust_crash=0; expected_crash=0
failed_files=""

run_one() {
  local file="$1" display="$2" expect_crash="$3"
  local rout="$WORK/rust.out" eout="$WORK/eris.out"
  local extra=()
  if [ "$MODE" = "full" ]; then extra=("full"); fi
  timeout "$TIMEOUT" "$RUST_MIRDUMP" "$file" "$display" "${extra[@]}" > "$rout" 2>/dev/null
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
  timeout "$TIMEOUT" "$ERIS_MIRDUMP" "$file" "$display" "${extra[@]}" > "$eout" 2>/dev/null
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

# Main corpus: every .ers in the repo except the rust-crash set,
# or the LIST shard when given.
if [ -n "${LIST:-}" ]; then
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    rel="${f#$ROOT/}"
    run_one "$f" "$rel" 0
  done < "$LIST"
else
  while IFS= read -r f; do
    rel="${f#$ROOT/}"
    run_one "$f" "$rel" 0
  done < <(find "$ROOT" -name '*.ers' \
             -not -path '*/compiler/target/*' \
             -not -path '*/edge/rust-crash/*' | sort)
fi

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
