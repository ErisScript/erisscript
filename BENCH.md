# Benchmarks

> **Note (2026-12-26):** These numbers were measured with the bootstrap
> compiler (the Rust implementation), after the post-Phase-10 fix round
> (Phase 10.5). Both the execution times and the compile times will be
> re-measured and this file replaced once the self-hosted ErisScript
> compiler (Phase 11) exists.

# ErisScript benchmark — execution speed & compile time (post Phase 10.5, re-collection)

Measured 2026-12-26, after the Phase 10.5 fix round (struct arrays, call
path, array fast paths, string append, binary size). This is the scheduled
re-collection replacing the post-Phase-10 numbers; the previous run's files
are kept as `RESULTS.prev.md` / `results.prev.json`.

**Strings refresh (post-join-fix):** after this re-collection, `Array.join`
was fixed (one-allocation two-pass build) and the **strings numbers only**
were re-measured the same day, with the same harness and method, against
compiler HEAD `b1e5a7a`. The strings row in the execution table, the
strings binary size, §4 and the summary below carry the refreshed numbers;
every other row is unchanged from the re-collection.
All outputs were verified **identical across languages** for every benchmark
before any number was accepted.

## Environment

| Item | Value |
|---|---|
| Machine | AMD EPYC 9D25 VM, 4 vCPUs visible, effective throughput ≈ 1.5 cores (all benchmarks here are single-threaded, so this does not skew results) |
| ErisScript | compiler at Phase 10.5 HEAD (commit `e1282d4`; strings refresh at `b1e5a7a`, which adds the `Array.join` fix and a tuple-stringification fix on top), programs built with `eris build --release` (LLVM 18 backend, -O3, overflow checks off), linked against the **release** runtime |
| eris compiler binary | **release build** of the compiler itself (`cargo build --release`) — changed from the previous run, whose compiler was a debug build; this is the owner's condition for this re-collection |
| Rust | rustc 1.100.1, `-O` |
| C | gcc 13.3.0, `-O2` |
| Node.js | v24.22.1 |
| Python | CPython 3.12.3 (reference point) |

Method: python3 harness (`bench.py`), `time.perf_counter` around each run,
median of 5 runs (3 for slow Python cases, 20 for hello). Peak RSS for sieve
via `/proc` VmHWM polling. Benchmark sources: `bench/` in this repository.

## Execution time (seconds, median — lower is better)

| Benchmark | ErisScript | (prev) | Rust | C | Node.js | Python |
|---|---:|---:|---:|---:|---:|---:|
| fib(38) recursive | **0.552** | 36.76 | 0.190 | 0.089 | 0.640 | 6.59 |
| sieve 10⁷ | **0.195** | 2.577 | 0.031 | 0.033 | 0.156 | 2.77 |
| intloop 10⁸ | **0.813** | 0.813 | 0.811 | 0.745 | 3.38 | 20.26 |
| strings (50k concat + split/join) | **0.019** | 20.13 | 0.004 | 0.004 | 0.106 | 8.81 |
| structs (10M value updates) | **0.0086** | 0.0093 | 0.0121 | 0.0101 | 0.120 | 1.71 |
| structs_stream (100k array × 100 passes) | **0.0329** | — (bug) | 0.0114 | 0.0097 | 0.209 | 1.92 |
| hello startup (per run) | **0.0014** | 0.0019 | 0.0013 | 0.0011 | 0.090 | 0.028 |

Outputs: fib `39088169`, sieve `664579`, intloop `681967468`,
strings `800000 / 50001 / true`, structs `8750060`,
structs_stream `9849977`, hello `hello` — identical in every language.

## Compile time (seconds, median of 3 — lower is better)

| Source | `eris build` (debug mode) | `eris build --release` | `eris check` | `rustc -O` | `gcc -O2` |
|---|---:|---:|---:|---:|---:|
| fib | 0.189 | 0.085 | 0.019 | 0.118 | 0.102 |
| sieve | 0.164 | 0.090 | 0.019 | 0.152 | 0.074 |
| structs | 0.191 | 0.094 | 0.025 | 0.135 | 0.076 |

(Previous run, debug-built compiler: `eris build` 0.20–0.24 s in both modes,
`eris check` 0.021 s, rustc 0.135–0.158 s.)

These are tiny files, so all numbers are dominated by process startup and
linking. With the release-built compiler, `eris build --release`
(0.085–0.094 s) is now **faster than `rustc -O`** on all three sources.
Debug-mode `eris build` (0.164–0.191 s) is the slowest eris mode — the link
step dominates there, which is consistent with the debug runtime archive
being 65 MB against the release archive's 27.6 MB. Type checking alone
(`eris check`) is 19–25 ms.

## Binary size (bytes, as built)

| Program | ErisScript (release) | ErisScript (debug) | Rust | C |
|---|---:|---:|---:|---:|
| hello | **349,496** | 17,119,696 | 4,492,328 | 15,960 |
| fib | 352,024 | — | 4,493,072 | 15,992 |
| sieve | 442,256 | — | 4,492,872 | 16,096 |
| intloop | 350,856 | — | 4,493,072 | 15,968 |
| strings | 435,024 | — | 4,495,264 | 16,232 |
| structs | 375,840 | — | 4,519,064 | 16,024 |
| structs_stream | 464,568 | — | 4,518,680 | 16,064 |

The previous run's ErisScript binaries were a constant ~24.4 MB (whole
runtime statically linked). Release builds are now **0.35–0.46 MB** — a
~70× reduction — and the size varies per program, because the link keeps
only the runtime parts the program uses (`--gc-sections`) and strips the
result. A release hello-world (0.35 MB) is now ~13× **smaller** than the
Rust one (4.5 MB). Debug-mode program builds remain large (hello
17.1 MB): they keep the full debug runtime and debug info by design, so
the size win is a release-build property.

## Peak RSS — sieve (MiB)

| ErisScript | Rust | C | Node.js | Python |
|---:|---:|---:|---:|---:|
| 11.6 | 11.6 | 11.1 | 76.4 | 19.5 |

The sieve array itself is 10 MB in every language. ErisScript's total
(11.6 MiB) means its runtime baseline is now ~1.5 MB — down from ~9 MB in
the previous run (19.5 MiB total) — and exactly matches Rust's total.

## Per-benchmark reading

### 1. fib — the call path is fixed; what remains is a normal native gap.
ErisScript 0.552 s, from 36.76 s — a **67× improvement**. fib(38) makes
~126.5M calls, so the implied all-in cost per call fell from ~290 ns to
~4.4 ns. The cause named last time (per-call frame registration for
exception stack traces, with two heap allocations per call) is gone: the
frame stack is now inline stores in the generated code, and release
programs no longer link a debug-built runtime. What remains is a plain
native gap: 2.9× behind Rust (0.190 s), 6.2× behind C (0.089 s) — and
ErisScript is now faster than Node (0.640 s) and 12× faster than Python
(6.59 s), where the previous run had it 5.3× *slower* than Python.
Note on method: the old `call` probe (20M leaf calls in a loop) no longer
isolates call cost — it now finishes in ~0.036 s because LLVM inlines the
leaf call and collapses the loop, which is itself evidence the call path
no longer blocks optimization. The fib-implied per-call figure above is
the honest one.

### 2. sieve — 13× faster; the rest is element-at-a-time work vs bulk ops.
ErisScript 0.195 s, from 2.577 s. The build probe (10M `push`es) now takes
**0.060 s, down from 1.72 s** (~6 ns per push, inline fast path), so array
construction is no longer the story. The remaining ~0.135 s is the marking
and counting loops, and the remaining gap to Rust/C (0.031/0.033 s, ~6×)
is the same structural difference in smaller form: ErisScript still fills
and touches the array one element at a time through bounds-checked
indexed access, while Rust fills with `vec![true; n+1]` and C with
`memset`, and both mark through raw pointers. ErisScript is 1.25× behind
Node (0.156 s) and 14× faster than Python. Memory is now at parity
(11.6 MiB, §RSS).

### 3. intloop — full parity with Rust, unchanged.
ErisScript 0.813 s = Rust 0.811 s, C 0.745 s (Eris 9% behind C). Pure
register arithmetic with a modulo per iteration: identical work,
identical speed, exactly as the previous run. Node is 4.2× slower,
Python 25×. The -O3 LLVM pipeline continues to deliver for compute on
local variables.

### 4. strings — concat fixed in the re-collection; `join` fixed in the refresh.
**Post-join-fix refresh (strings only):** ErisScript **0.019 s**, down
from 18.28 s in the re-collection (and 20.13 s in the post-Phase-10 run)
— a ~970× improvement on the re-collection figure. Probes, rebuilt and
re-run for this refresh:

- concat-only (the benchmark's first loop, `s = s + piece` × 50k):
  **0.003 s** (unchanged; the re-collection already had it down from
  ~12.9 s via in-place growth for self-append on a uniquely-owned
  string).
- split-only (concat + `s.split("e")` → 50,001 parts): 0.015 s total, so
  split itself is ~0.012 s.
- join (concat + split + `parts.join("e")`): **0.016 s total**, so
  `join` itself is now ~0.001 s — down from ~18.4 s. The fix builds the
  result in one allocation with a two-pass runtime helper instead of
  concatenating incrementally, removing the quadratic copying
  (~20 GB of copies) the re-collection attributed to it.

Against peers the refreshed total is ~4.3× Rust (0.004 s) and ~4.5× C
(0.004 s), 5.6× faster than Node (0.106 s) and ~470× faster than Python
(8.81 s). What remains of the 0.019 s is mostly `split` (~0.012 s):
string building by append and by join are both fixed now, and the
residual gap to Rust/C is ordinary per-operation overhead, not a
quadratic term.

### 5. structs — value types still fastest locally; struct arrays now work.
Locals form (10 Vec3 values × 1M passes = 10M updates, identical op count
and checksum in every language): ErisScript **0.0086 s — again the
fastest of the natives** (Rust 0.0121, C 0.0101). Representation note
unchanged: ErisScript uses 10 struct locals; Rust/C use a 10-element
array; JS mutates 10 heap objects; Python uses 10 lists; the working set
is L1-resident in all versions by design.

Streaming form (100k-element `Vec3` array × 100 passes) — **new for
ErisScript**: 0.0329 s with the correct checksum (`9849977`). The
struct-array corruption found by the previous run (8-byte element stride)
is fixed, and this form now runs as a real `Vec3[]` (push-built, indexed
field updates `a[i].x += …`). It is 2.9× behind Rust (0.0114 s) and 3.4×
behind C (0.0097 s) — per-element work goes through bounds-checked array
indexing on an RC-managed heap array, against Rust/C iterating raw
slices — and 6.3× faster than Node (0.209 s), 58× faster than Python
(1.92 s).

### 6. hello — startup at parity, and the size cost is gone.
ErisScript 1.4 ms per run vs Rust 1.3 ms, C 1.1 ms, Node 90 ms,
Python 28 ms. Startup remains native-class, and the previous run's real
hello-world cost — 24.4 MB on disk — is now 0.35 MB in release builds
(see the size table).

## Summary

- **Fixed by the Phase 10.5 round, by the numbers**: function calls
  (fib 67× faster; ~290 → ~4.4 ns/call implied; now ahead of Node),
  bulk array construction (sieve build 1.72 → 0.060 s; sieve total 13×),
  string append (concat probe ~12.9 → 0.003 s), `Array.join`
  (post-re-collection fix; strings total 18.28 → 0.019 s in the refresh,
  join itself ~18.4 s → ~0.001 s), struct arrays
  (corruption fixed; streaming form runs, 0.0329 s), binary size
  (24.4 MB → 0.35 MB release hello), runtime memory baseline
  (sieve RSS 19.5 → 11.6 MiB, equal to Rust), compile time with the
  release-built compiler (`eris build --release` beats `rustc -O` on
  these sources).
- **At parity or better**: register arithmetic (intloop = Rust),
  value-type math (structs, fastest of the natives), startup time,
  memory footprint, release binary size (smaller than Rust's).
- **Still behind, with named causes**: sieve marking loops
  (bounds-checked element access vs memset/raw pointers; 6× behind
  Rust/C in absolute small numbers), fib's residual call gap
  (2.9× Rust), struct-array streaming (checked indexing vs raw slices;
  2.9× Rust), strings' residual (0.019 s vs Rust/C 0.004 s, now mostly
  `split`'s per-part work — a constant-factor gap, not a quadratic one).

Priority order implied by the numbers: (1) cheaper indexed
access / a bulk-fill path for arrays (sieve, structs_stream), (2) the
residual per-call overhead (fib), (3) per-part string overhead in
`split` (strings).
