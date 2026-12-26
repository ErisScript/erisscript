#!/bin/sh
# End-to-end verification of the Phase 7 milestone program (M2):
# examples/json_stats.ers reads a JSON file, parses it into a
# typed shape, aggregates, and writes a result file.
#
# Checks, in a scratch directory under the repo:
#   1. the program's stdout matches examples/json_stats.expected.txt
#   2. the written report file parses back into the typed Report
#      shape with the expected values (scripts/m2_check.ers)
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
ERIS_ABS="$(cd "$(dirname "$ERIS")" && pwd)/$(basename "$ERIS")"
ROOT="$PWD"
SCRATCH="$PWD/.m2-scratch"
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
trap 'rm -rf "$SCRATCH"' EXIT
cp examples/json_stats.input.json "$SCRATCH/input.json"
out="$(cd "$SCRATCH" && "$ERIS_ABS" run "$ROOT/examples/json_stats.ers" input.json report.json)"
echo "$out"
[ "$out" = "$(cat examples/json_stats.expected.txt)" ] || {
    echo "M2 FAIL: stdout mismatch" >&2
    exit 1
}
check="$("$ERIS" run scripts/m2_check.ers "$SCRATCH/report.json")"
echo "$check"
[ "$check" = "$(cat examples/json_stats.output.expected.txt)" ] || {
    echo "M2 FAIL: report file content mismatch" >&2
    exit 1
}
echo "M2 OK: json_stats verified end to end"
