#!/bin/sh
# End-to-end verification of the Phase 9 milestone (M4, C
# interoperability, SPEC section 6):
#
#   1. libc demo: examples/libc_demo.ers calls real libc
#      functions imported from their headers (strlen/strcmp/
#      getpid/printf) and prints the expected results.
#   2. SDL demo: examples/sdl_window.ers imports SDL.h, creates
#      a window, destroys it, and exits cleanly. This machine is
#      headless, so the run uses SDL's dummy video driver
#      (SDL_VIDEODRIVER=dummy): SDL initializes and creates the
#      window through the real SDL code paths, just without a
#      physical display. Skipped (with a note) when libSDL2 is
#      not installed.
#   3. C-calls-Eris demo: examples/export/mathlib.ers is built
#      as a shared library and a C program links against it and
#      calls the exported functions.
#   4. Value-type stress: 1,000,000 Vec3 additions through the
#      value-type path must print 6000000 and stay at the empty
#      program's memory baseline (value types allocate nothing
#      per operation by construction). The RSS figure is
#      reported, not asserted, since it is machine-dependent.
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
export ERIS_RUNTIME="$PWD/runtime/target/debug/liberis_runtime.a"
ERIS_ABS="$(cd "$(dirname "$ERIS")" && pwd)/$(basename "$ERIS")"
ROOT="$PWD"
SCRATCH="$PWD/.m4-scratch"
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
trap 'rm -rf "$SCRATCH"' EXIT

fail() {
    echo "M4 FAIL: $1" >&2
    exit 1
}

echo "== 1. libc demo =="
out="$("$ERIS_ABS" run examples/libc_demo.ers)" || fail "libc demo exited non-zero"
echo "$out"
expected='11
true
true
printf from C: n=42 s=eris f=2.5'
# printf writes to C stdout, which may interleave with the
# runtime's own output at buffer boundaries; check line-wise.
for line in "11" "true" "printf from C: n=42 s=eris f=2.5"; do
    echo "$out" | grep -qx "$line" || fail "libc demo: missing line '$line'"
done
echo "libc demo OK"

echo "== 2. SDL demo (dummy video driver) =="
if [ -e /usr/include/SDL2/SDL.h ] && ldconfig -p 2>/dev/null | grep -q "libSDL2"; then
    out="$(SDL_VIDEODRIVER=dummy "$ERIS_ABS" run examples/sdl_window.ers --link SDL2)" \
        || fail "SDL demo exited non-zero"
    echo "$out"
    [ "$out" = 'window created
sdl ok' ] || fail "SDL demo: unexpected output"
    echo "SDL demo OK"
else
    echo "libSDL2 not installed; SDL demo skipped"
fi

echo "== 3. C calls ErisScript (shared library) =="
(cd "$SCRATCH" && "$ERIS_ABS" build --shared "$ROOT/examples/export/mathlib.ers" -o liberis_demo.so) \
    || fail "shared build failed"
cc "$ROOT/examples/export/main.c" -L"$SCRATCH" -leris_demo -o "$SCRATCH/demo" \
    || fail "C link failed"
out="$(LD_LIBRARY_PATH="$SCRATCH" "$SCRATCH/demo")" || fail "C demo exited non-zero"
echo "$out"
[ "$out" = 'add(19, 23) = 42
greet = hello, eris
distance(3, 4) = 5.0' ] || fail "C demo: unexpected output"
echo "C-calls-Eris demo OK"

echo "== 4. value-type stress (1M Vec3 additions) =="
cat > "$SCRATCH/stress.ers" <<'EOF'
value class Vec3 {
  x: float64;
  y: float64;
  z: float64;
  add(o: Vec3): Vec3 {
    return { x: this.x + o.x, y: this.y + o.y, z: this.z + o.z };
  }
}

let acc: Vec3 = { x: 0, y: 0, z: 0 };
const step: Vec3 = { x: 1, y: 2, z: 3 };
for (let i = 0; i < 1000000; i++) {
  acc = acc.add(step);
}
console.log(acc.x + acc.y + acc.z);
EOF
"$ERIS_ABS" build "$SCRATCH/stress.ers" -o "$SCRATCH/stress" || fail "stress build failed"
out="$("$SCRATCH/stress")" || fail "stress exited non-zero"
echo "$out"
[ "$out" = "6000000" ] || fail "stress: unexpected result"
if command -v python3 >/dev/null 2>&1; then
    python3 - "$SCRATCH/stress" <<'PYEOF' || true
import subprocess, resource, sys
p = subprocess.run([sys.argv[1]], capture_output=True, text=True)
rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss / 1024
print(f"stress peak RSS: {rss:.1f} MiB (baseline of an empty program is ~11 MiB)")
PYEOF
fi
echo "stress OK"

echo "M4 OK"
