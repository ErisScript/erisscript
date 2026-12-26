#!/bin/sh
# Phase 0 smoke test: build the inkwell experiment, link it, run it.
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
cd compiler
flock -w 1800 ~/workspace/.cargo-build.lock env CARGO_BUILD_JOBS=2 cargo build --bin llvm_hello
cd ..
obj="$(mktemp -d)/hello.o"
bin="$(mktemp -d)/hello"
compiler/target/debug/llvm_hello "$obj"
cc "$obj" -o "$bin"
"$bin" | tee /tmp/eris_smoke_out.txt
grep -q "Hello from ErisScript" /tmp/eris_smoke_out.txt
echo "SMOKE OK"
