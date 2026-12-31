# Benchmarks

English | [日本語](BENCH_ja.md)

## Introduction

ErisScript does not claim to beat Rust / C on every workload.

Here we honestly publish current code generation quality and runtime characteristics on **small microbenchmarks**, including measurement conditions, what the optimizations actually do, and unfavorable results.

---

## Linux x64 — v1.3.3 Self-hosted Measurements (2026-12-30)

- Environment: Ubuntu 24.04 VM, Linux x64
- Compiler: self-hosted `eris 1.3.3` (`--release`, `ERIS_NO_CACHE=1`)
- Baselines: Rust (`rustc -O`) / C (`gcc -O3`)
- Method: 1 warmup + interleaved round-robin runs  
  - `structs`: 9 runs  
  - Others: 5 runs  
- Values: **median ± standard deviation (min–max)**
- Exact stdout match confirmed for all items

### Execution Time (seconds; lower is faster)

| Benchmark | ErisScript | Rust (`rustc -O`) | C (`gcc -O3`) | vs Rust | vs C | Notes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `structs` (`Vec3[10] × 50M`) | **0.1845 ± 0.0075** | 0.3193 ± 0.0116 | 0.1859 ± 0.0092 | **1.73×** | **1.01×** | TBAA + LICM/SIMD |
| `intloop` (`10⁸`) | 0.5564 ± 0.0158 | 0.6199 ± 0.0258 | 0.6425 ± 0.0107 | **1.11×** | **1.15×** | `urem` fast path |
| `sieve` (`10 × 10⁷`) | 0.5292 ± 0.0471 | 0.5479 ± 0.0303 | 0.5491 ± 0.0401 | **1.04×** | **1.04×** | Tied within noise |
| `strings` (`300 × 800KB`) | 0.2977 ± 0.0727 | 0.8915 ± 0.1561 | 0.6257 ± 0.1119 | **2.99×** | **2.10×** | Lazy split view |
| `fib(40)` (runtime arg) | 0.0143 ± 0.0003 | 0.4220 ± 0.0080 | 0.3503 ± 0.0061 | **29.50×** | **24.49×** | Recurrence transform (see below) |
| `hello` (startup only) | 0.0025 ± 0.0003 | 0.0027 ± 0.0004 | 0.0022 ± 0.0001 | — | — | Startup reference |

### Compile Time & Binary Size

| Benchmark | Compile (s) | Unstripped | Stripped |
| --- | ---: | ---: | ---: |
| `structs` / `intloop` / `sieve` / `hello` | 0.09–0.14 | 113,912 B | 100,496 B (98.1 KB) |
| `strings` | 0.117 | 118,008 B | 104,592 B |
| `fib` | 0.231 | 134,608 B | 116,952 B |

---

## Technical Notes for Each Benchmark

### 1. `fib` — NOT "20–30× faster function calls"

We verified this is **not constant folding** by reading the input from a CLI argument at runtime.

Actual transformation:

1. Pure 1-argument integer self-recursive functions are **inlined by 1 level**
2. LLVM's CSE (common subexpression elimination) merges duplicate calls
3. As a result, the recurrence is effectively transformed into  
   `fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)`

Time complexity is reduced from $O(1.618^n)$ to $O(1.466^n)$.  
This number reflects the **result of an optimization**, not raw function call performance.

### 2. `structs` — Major improvement in v1.3.3

At v1.3.0, this was 0.39× vs Rust (2.55× slower).  
In v1.3.3, attaching TBAA metadata to array element accesses allowed LLVM to prove non-aliasing, enabling LICM and SLP vectorization for a **4.36× speedup** (1.73× vs Rust, matching C).

### 3. `intloop` — `urem` vs `srem`

ErisScript `--release` takes an unsigned remainder `urem` fast path for non-negative values.  
Rust emits signed `srem`, creating a difference in instruction count.

### 4. `strings` — Lazy split view

ErisScript's `s.split(...)` uses a lazy split view via `FLAG_LAZY_SPLIT`.  
This data structure strategy differs from eagerly building all slices like Rust's `split().collect::<Vec<_>>()`. The final output matches identically.

### 5. `sieve` — Tied within noise

Distributions overlap, making it effectively equal to Rust / C.

### 6. `hello` — Reference value, not a performance comparison

Since execution takes only a few milliseconds of startup latency, it is treated as a reference for binary size and startup cost rather than a compute comparison.

---

## Past Version Measurements

For detailed history (v1.0.0–v1.3.1), refer to past repository commits and release notes as needed.  
Here we mainly publish the latest v1.3.3 results.

Summary of key changes:

| Version | Highlights |
| --- | --- |
| v1.3.3 | 4.36× speedup on `structs` via TBAA optimization |
| v1.3.0 | Re-measured under fair conditions; explicitly noted `structs` was still slow |
| v1.2.0 | Stack allocation, SSO, cycle collection, etc. |
| v1.1.0 | Wasm output, JSX, `.wasm` imports |

---

## Local Reproduction

Benchmark sources live in `bench/`.

```bash
ERIS_NO_CACHE=1 eris build bench/fib.ers --release -o /tmp/fib
/tmp/fib 40
```

Rust / C versions are in the same directory. Compare on the same machine under the same conditions.
