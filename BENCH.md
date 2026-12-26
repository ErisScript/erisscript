# Benchmarks

> **Note (2026-12-26):** These numbers were measured with the bootstrap
> compiler (the Rust implementation). Both the execution times and the
> compile times will be re-measured and this file replaced once the
> self-hosted ErisScript compiler (Phase 11) exists.

# ErisScript benchmark — execution speed & compile time (post Phase 10)

Measured 2026-12-26, after Phase 10 (build modes, RC elision, lld linking).
All outputs were verified **identical across languages** for every benchmark
before any number was accepted.

## Environment

| Item | Value |
|---|---|
| Machine | AMD EPYC 9D25 VM, 4 vCPUs visible, effective throughput ≈ 1.5 cores (all benchmarks here are single-threaded, so this does not skew results) |
| ErisScript | compiler at Phase 10 (commit `1e6b14a`), programs built with `eris build --release` (LLVM 18 backend, -O3, overflow checks off) |
| eris compiler binary | **debug build** of the compiler itself — this inflates `eris build` times; a release-built compiler would be faster |
| Rust | rustc 1.100.1, `-O` |
| C | gcc 13.3.0, `-O2` |
| Node.js | v24.22.1 |
| Python | CPython 3.12.3 (reference point) |

Method: python3 harness (`bench.py`), `time.perf_counter` around each run,
median of 5 runs (3 for slow Python cases, 20 for hello). Peak RSS for sieve
via `/proc` VmHWM polling. Benchmark sources: `bench/` in this repository.

## Execution time (seconds, median — lower is better)

| Benchmark | ErisScript | Rust | C | Node.js | Python |
|---|---:|---:|---:|---:|---:|
| fib(38) recursive | **36.76** | 0.208 | 0.086 | 0.649 | 6.90 |
| sieve 10⁷ | **2.577** | 0.031 | 0.032 | 0.149 | 2.842 |
| intloop 10⁸ | **0.813** | 0.811 | 0.758 | 3.395 | 20.12 |
| strings (50k concat + split/join) | **20.13** | 0.009 | 0.004 | 0.108 | 8.57 |
| structs (10M value updates) | **0.0093** | 0.0127 | 0.0105 | 0.110 | 1.714 |
| structs_stream (100k array × 100 passes) | — (see §5) | 0.0120 | 0.0103 | 0.218 | 1.832 |
| hello startup (per run) | **0.0019** | 0.0015 | 0.0010 | 0.089 | 0.026 |

Outputs: fib `39088169`, sieve `664579`, intloop `681967468`,
strings `800000 / 50001 / true`, structs `8750060`,
structs_stream `9849977`, hello `hello` — identical in every language.

## Compile time (seconds, median of 3 — lower is better)

| Source | `eris build` (debug mode) | `eris build --release` | `eris check` | `rustc -O` | `gcc -O2` |
|---|---:|---:|---:|---:|---:|
| fib | 0.202 | 0.199 | 0.021 | 0.138 | 0.108 |
| sieve | 0.237 | 0.196 | 0.021 | 0.158 | 0.084 |
| structs | 0.234 | 0.214 | 0.021 | 0.135 | 0.071 |

These are tiny files, so all numbers are dominated by process startup and
linking. Two honest notes: the eris compiler binary itself is a debug build
(its own startup/parse work is unoptimized), and `eris build` includes the
full link via the built-in lld. Type checking alone (`eris check`) is 21 ms.

## Binary size (bytes, as built)

| Program | ErisScript | Rust | C |
|---|---:|---:|---:|
| hello | 24,415,808 | 4,492,328 | 15,960 |
| fib | 24,416,552 | 4,493,072 | 15,992 |
| structs | 24,417,024 | 4,519,064 | 16,024 |

The ErisScript size is essentially constant (~24.4 MB) regardless of the
program: the whole runtime (scheduler, cycle collector, std support incl.
regex) is statically linked into every binary. It is a fixed cost, not
per-program growth — but a 24 MB hello-world is a real distribution cost
that library-level dead-code stripping has not addressed yet.

## Peak RSS — sieve (MiB)

| ErisScript | Rust | C | Node.js | Python |
|---:|---:|---:|---:|---:|
| 19.5 | 11.6 | 10.8 | 76.5 | 19.5 |

The sieve array itself is 10 MB in every language; ErisScript's total
(19.5 MiB) means its runtime baseline is ~9 MB — in line with the lean
memory profile measured in earlier phases, and far below Node's 76.5 MiB.

## Per-benchmark reading

### 1. fib — function calls are ~150× too expensive. The one real red flag.
ErisScript 36.76 s vs Rust 0.208 s (177×) and C 0.086 s (425×). ErisScript
is even 5.3× slower than CPython here. Attribution is precise, from probes:
a trivial leaf function `inc(x) { return x + 1 }` called 20M times costs
**~265 ns per call** (5.29 s total), and fib's 126M calls at the measured
total imply ~290 ns/call — the call path explains essentially all of it.
Straight-line arithmetic is *not* slow (see intloop), so this is the call
sequence itself: the per-call frame registration used for exception stack
traces plus the surrounding call machinery. Until that path is optimized
(or the frame registration made lazy/cheap), recursive and call-heavy
ErisScript code will be far from native speed. **This is the highest-value
performance fix currently known.**

### 2. sieve — bulk array construction dominates, not the marking loops.
ErisScript 2.577 s vs Rust/C ~0.03 s (84×). Decomposition probes:
building the 10M-element `bool[]` with individual `push` calls takes
**1.72 s (two-thirds of the total)** — each push is a runtime call with
length/capacity bookkeeping (~170 ns/element), while Rust's
`vec![true; n+1]` and C's `memset` fill in one bulk operation. The marking
loops account for the remaining ~0.86 s (indexed accesses with bounds
checks; a separate probe measured ~73 ns per indexed read-modify-write
pair on `int[]`). Counting adds <0.05 s. The language currently has no
bulk-fill array constructor; that, plus cheaper indexed access, is the gap.
Memory is fine: 19.5 MiB peak, same as Python, ~9 MB over the array itself.

### 3. intloop — full parity with Rust. The LLVM backend delivers.
ErisScript 0.813 s = Rust 0.811 s, C 0.758 s (Eris 7% behind C, within
reach). Pure register arithmetic with a modulo per iteration: identical
work, identical speed. Node is 4.2× slower, Python 25×. This is the
evidence that the -O3 LLVM pipeline and the release mode work as intended
for compute on local variables.

### 4. strings — the known weak spot, measured and attributed.
ErisScript 20.13 s vs Rust 0.009 s, C 0.004 s, Node 0.108 s, Python 8.57 s.
ErisScript strings are immutable heap values, so `s = s + piece` copies the
whole accumulated string every iteration: ~20 GB of total copying for this
workload, with no rope, builder, or amortized buffer behind `+`. Scaling
probes (5k/15k/50k concats: 0.027 s / 0.80 s / 12.9 s concat-only) show
worse-than-quadratic growth: in the 50k concat-only run, **8.2 s of 12.9 s
is kernel time** — page faults and mmap churn from allocating ever-larger
fresh strings and discarding the previous one each step. The remaining
~7 s of the full benchmark is the split/join round trip (50,001 small part
strings). The per-allocation registry overhead known from Phase 10
(~657 ns per create/discard cycle) accounts for only ~0.03 s here — it is
*not* the main cost; the copy volume and allocation churn are. A string
builder (or concat that reuses a uniquely-owned buffer) would change this
number by orders of magnitude; today it is the language's slowest common
operation relative to peers.

### 5. structs — value types are at native speed; struct *arrays* are broken.
Main form (10 Vec3 values × 1M passes = 10M updates, identical op count and
checksum in every language): ErisScript **0.0093 s — the fastest of the
natives** (Rust 0.0127, C 0.0105), because `struct` values live inline in
stack slots with no heap and no refcounting, exactly as designed.
Representation note: ErisScript uses 10 struct locals; Rust/C use a
10-element array; JS mutates 10 heap objects in place; Python uses 10
lists. The working set is L1-resident in all versions by design, so this
measures value-math throughput, not memory streaming.

**Compiler bug found by this benchmark** (full write-up in
`bench/BUG-REPORT-struct-arrays.md`): arrays of structs larger than 8 bytes are
corrupted — elements are stored with an 8-byte stride regardless of struct
size, so fields read back other elements' data. `Vec3[]` therefore could
not be used for ErisScript at all. The streaming form (100k-element array
× 100 passes) is reported for the other languages only: Rust 0.0120 s,
C 0.0103 s, JS 0.218 s, Python 1.832 s. The language's own test suite does
not catch the bug (its struct-array reads happen to coincide with the
corrupted layout). Fixing the EK_BLOB element size is a prerequisite for
any struct-array workload.

### 6. hello — startup is native-class.
ErisScript 1.9 ms per run vs Rust 1.5 ms, C 1.0 ms, Node 89 ms,
Python 26 ms. A compiled ErisScript program starts like a compiled
program; there is no VM or runtime boot cost of consequence. The cost is
in file size instead: 24.4 MB on disk (see size table).

## Summary

- **At parity or better**: register arithmetic (intloop), value-type math
  (structs), startup time, memory footprint, compile time (same league as
  rustc despite the compiler itself being a debug build; `eris check`
  is 21 ms).
- **Far behind, with named causes**: function calls (~265 ns/call — fib
  is 177× slower than Rust and 5× slower than Python), bulk array
  construction and indexed access (sieve 84×), immutable-string
  concatenation (strings ~2000× vs Rust, 2.3× slower than Python).
- **Broken, not just slow**: arrays of structs >8 bytes corrupt data
  (8-byte element stride bug). This blocks the struct-array showcase and
  any real struct-array workload until fixed.
- **Distribution cost**: every binary carries the full ~24.4 MB runtime.

Priority order implied by the numbers: (1) fix the struct-array stride
bug (correctness), (2) cheapen the function-call path (fib), (3) bulk
array fill + cheaper indexed access (sieve), (4) a string builder or
owning-concat fast path (strings), (5) link-time stripping of the runtime
(binary size).
