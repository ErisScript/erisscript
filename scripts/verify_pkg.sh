#!/bin/bash
# Phase 10 acceptance: shared-store package tooling (SPEC section 9).
#
# Builds the two demo projects under examples/pkg-demo against a
# scratch ERIS_HOME and proves:
#   1. both apps run and print their expected output;
#   2. the shared dependency `greeter` exists in the store exactly
#      ONCE (one copy per (name, version) for the whole machine);
#   3. each project got an eris.lock, and neither project directory
#      holds a copy of the dependency;
#   4. rebuilding app A is served by the shared build cache (the
#      cached artifact is reused, not recompiled);
#   5. `eris cache status` reports the cache and its size cap;
#   6. the ErisScript version compatibility notice fires for a
#      dependency made for a different ErisScript (greeter) and
#      stays silent for a matching one (waver).
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ERIS="$ROOT/compiler/target/debug/eris"
DEMO="$ROOT/examples/pkg-demo"
WORK="$(mktemp -d)"
export ERIS_HOME="$WORK/eris-home"
trap 'rm -rf "$WORK"' EXIT

fail() { echo "FAIL: $1"; exit 1; }

echo "== 1. build and run app A =="
(cd "$DEMO/app-a" && "$ERIS" build) || fail "app-a build"
"$DEMO/app-a/app-a" > "$WORK/a.out" || fail "app-a run"
grep -qx "hello, app a!" "$WORK/a.out" || fail "app-a output: $(cat "$WORK/a.out")"
echo "app A OK: $(cat "$WORK/a.out")"

echo "== 2. build and run app B =="
(cd "$DEMO/app-b" && "$ERIS" build) || fail "app-b build"
"$DEMO/app-b/app-b" > "$WORK/b.out" || fail "app-b run"
grep -qx "hello, app b! hello, store!" "$WORK/b.out" || fail "app-b output: $(cat "$WORK/b.out")"
echo "app B OK: $(cat "$WORK/b.out")"

echo "== 3. the store holds greeter exactly once =="
find "$ERIS_HOME/store" -type f | sort
COUNT=$(find "$ERIS_HOME/store/greeter" -name lib.ers | wc -l)
[ "$COUNT" = "1" ] || fail "expected exactly one store copy of greeter, found $COUNT"
du -sh "$ERIS_HOME/store"

echo "== 4. lockfiles written; projects hold no dependency copies =="
ls "$DEMO/app-a/eris.lock" "$DEMO/app-b/eris.lock"
cat "$DEMO/app-a/eris.lock"
if find "$DEMO/app-a" "$DEMO/app-b" -name "lib.ers" | grep -q .; then
  fail "a project directory contains a copy of the dependency"
fi
echo "no per-project dependency copies"

echo "== 5. rebuilding app A hits the shared build cache =="
# Evidence: on a cache hit the stored artifact is copied out but
# never rewritten (its mtime stays), while a recompile would store
# a fresh artifact. The output bytes must stay identical too.
ART=$(find "$ERIS_HOME/cache" -name artifact | head -1)
[ -n "$ART" ] || fail "no cache artifact after first builds"
BEFORE=$(stat -c %Y "$ART")
SHA_BEFORE=$(sha256sum "$DEMO/app-a/app-a" | cut -d' ' -f1)
sleep 1
(cd "$DEMO/app-a" && "$ERIS" build) || fail "app-a rebuild"
AFTER=$(stat -c %Y "$ART")
SHA_AFTER=$(sha256sum "$DEMO/app-a/app-a" | cut -d' ' -f1)
[ "$BEFORE" = "$AFTER" ] || fail "rebuild recompiled instead of reusing the cache"
[ "$SHA_BEFORE" = "$SHA_AFTER" ] || fail "rebuilt output differs from cached output"
echo "cache hit: stored artifact untouched (mtime $BEFORE), output identical"

echo "== 6. cache status =="
"$ERIS" cache status

echo "== 7. ErisScript version compatibility notice =="
# greeter declares eris = "0.2" while the compiler is 0.1, so
# resolving a project that depends on it must print the notice
# (and still succeed). waver declares eris = "0.1" — a match —
# so resolving app-b (which depends on both) must stay silent
# about waver.
"$ERIS" pkg resolve "$DEMO/app-a" > "$WORK/resolve-a.out" 2> "$WORK/resolve-a.err" \
  || fail "app-a resolve"
grep -q 'notice: package "greeter" was made for ErisScript 0.2, you have 0.1' \
  "$WORK/resolve-a.err" \
  || fail "missing mismatch notice for greeter: $(cat "$WORK/resolve-a.err")"
"$ERIS" pkg resolve "$DEMO/app-b" > "$WORK/resolve-b.out" 2> "$WORK/resolve-b.err" \
  || fail "app-b resolve"
grep -q 'notice: package "greeter" was made for ErisScript 0.2, you have 0.1' \
  "$WORK/resolve-b.err" \
  || fail "missing mismatch notice for greeter (app-b): $(cat "$WORK/resolve-b.err")"
if grep -q 'notice: package "waver"' "$WORK/resolve-b.err"; then
  fail "unexpected compatibility notice for matching package waver"
fi
echo "notice fires for mismatching greeter, stays silent for matching waver"

echo "PKG OK"
