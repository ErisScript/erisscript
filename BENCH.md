# Benchmarks

English | [日本語](BENCH_ja.md)

## Introduction

ErisScript does not claim to beat Rust / C on every workload.

Here we honestly publish current code generation quality and runtime characteristics on **small microbenchmarks** plus broader v1.5 stdlib/compiler metrics, including measurement conditions, what the optimizations actually do, and unfavorable results.

---

## Linux x64 — v1.5.0 Self-hosted Measurements (2027-01-02)

- Environment: GitHub Actions `ubuntu-24.04` VM, Linux x64
- Compiler: self-hosted `eris_stage2` from `dev` commit `80c99b8` (PR #195, pre-bump `ERIS_VERSION=1.4.3`; measured via [`bench-dev.yml` run `53270581784`](https://github.com/ErisScript/erisscript/actions/runs/53270581784))
- Baselines: Rust (`rustc -O`) / C (`gcc -O3`) on the same runner
- Method: warmup + repeated runs (`structs`: 7 runs; others: 5 runs)
- Values: **median ± standard deviation (min–max)**
- Exact stdout match confirmed for all items

### Execution Time (seconds; lower is faster)

| Benchmark | ErisScript | Rust (`rustc -O`) | C (`gcc -O3`) | vs Rust | vs C | Notes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `structs` (`Vec3[10] × 50M`) | **0.1078 ± 0.0008** (0.1066–0.1087) | 0.1909 ± 0.0005 | 0.1072 ± 0.0002 | **1.77×** | 0.99× | TBAA + LICM/SIMD (191 ops) |
| `intloop` (`10⁸`) | **0.3205 ± 0.0009** (0.3197–0.3222) | 0.4199 ± 0.0004 | 0.3648 ± 0.0005 | **1.31×** | **1.14×** | `urem` fast path |
| `sieve` (`10 × 10⁷`) | **0.2990 ± 0.0006** (0.2982–0.2998) | 0.3121 ± 0.0005 | 0.3171 ± 0.0002 | **1.04×** | **1.06×** | Slightly ahead of Rust/C |
| `strings` (`300 × 800KB`) | **0.1733 ± 0.0015** (0.1724–0.1761) | 0.3336 ± 0.0008 | 0.2184 ± 0.0015 | **1.92×** | **1.26×** | Lazy split view |
| `fib(40)` (runtime arg) | **0.0070 ± 0.0000** (0.0070–0.0071) | 0.2585 ± 0.0016 | 0.1382 ± 0.0004 | **36.93×** | **19.74×** | Recurrence + no-frame release opt |
| `hello` (startup only) | **0.0004 ± 0.0000** (0.0004–0.0005) | 0.0005 ± 0.0000 | 0.0003 ± 0.0000 | **1.25×** | 0.75× | Startup reference |

### Compile Time & Binary Size

| Benchmark | Cold release (ms) | Warm cache hit (ms) | Unstripped | Stripped |
| --- | ---: | ---: | ---: | ---: |
| `structs` | 67.2 | 32.8 | 123,464 B | 108,704 B |
| `intloop` | 55.9 | 30.3 | 123,464 B | 108,704 B |
| `sieve` | 58.3 | 29.8 | 123,456 B | 108,704 B |
| `strings` | 61.4 | 31.3 | 123,464 B | 108,704 B |
| `fib` | 120.6 | 31.9 | 148,744 B | 129,256 B |
| `hello` | 53.2 | 30.9 | 123,456 B | 108,704 B |

### Compiler & Runtime Sizes

| Artifact | Unstripped | Stripped |
| --- | ---: | ---: |
| Bootstrap compiler | 3,921,553 B | 3,792,712 B |
| `eris_stage1` | 6,143,992 B | 5,981,712 B |
| `eris_stage2` | 6,723,160 B | 6,560,048 B |
| `liberis_rt_self.a` | 254,150 B | — |
| `liberis_rt_wasm.a` | 59,724 B | — |
| `liberis_rt_wasm_component.a` | 62,732 B | — |

`eris_stage2` LLVM codegen timing (`ERIS_TIMINGS=1`): `ir=3398ms`, `verify=0ms`, `emit=107320ms`, `total=110718ms` (`O3`).

### Broader v1.5 Workloads (Compile Time, Cache & Binary Size)

| Workload | Cold release (ms) | Warm cache hit (ms) | Unstripped | Stripped | Runtime (s) | Notes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `bce_loop_range` | 68.9 | 30.3 | 123,472 B | 108,704 B | 0.0004 | Branch-range BCE |
| `struct_op_overload` | 53.1 | 30.0 | 123,472 B | 108,704 B | 0.0004 | Value struct ops |
| `std_math` | 194.9 | 31.0 | 144,944 B | 129,184 B | 0.0004 | `std:math` |
| `std_simd` | 83.1 | 31.4 | 123,464 B | 108,704 B | 0.0004 | 136 SIMD ops |
| `std_gc` | 85.6 | 31.7 | 127,632 B | 112,800 B | 0.0004 | Incremental GC control |
| `std_compress` | 1999.5 | 32.1 | 238,232 B | 219,296 B | 0.0005 | Cold build heavy (tracked before PR #197 DCE) |
| `std_crypto_x25519` | 1432.2 | 32.1 | 196,184 B | 178,336 B | 0.0088 | X25519 key exchange |
| `std_crypto_aesgcm` | 1503.1 | 32.5 | 229,656 B | 207,080 B | 0.0010 | AES-256-GCM |
| `std_crypto_ed25519` | 1985.8 | 31.7 | 275,304 B | 252,136 B | 0.0569 | Ed25519 sign/verify |
| `std_crypto_argon2id` | 1721.4 | 31.0 | 225,336 B | 207,008 B | 0.0279 | Argon2id KDF |

> Note: Early reachability DCE (`computeLiveFnDecls()` in PR #197) landed after run `53270581784` to reduce cold compile time on large std modules such as `std_compress` and `std_crypto_*`.

---

## Technical Notes for Each Benchmark

### 1. `fib` — NOT "30–40× faster function calls"

We verified this is **not constant folding** by reading the input from a CLI argument at runtime.

Actual transformation:

1. Pure 1-argument integer self-recursive functions are **inlined by 1 level**
2. In `--release`, pure leaf and pure self-recursive functions skip `eris_frame_push`/`pop`/`set_line` stack-trace hooks (PR #195)
3. LLVM's CSE (common subexpression elimination) merges duplicate calls, rewriting the recurrence to  
   `fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)`

Time complexity is reduced from $O(1.618^n)$ to $O(1.466^n)$. Skipping release frame-trace hooks cut `fib(40)` from `1.2745s` (regressed when trace hooks were added unconditionally) down to **`0.0070s`** (36.93× vs Rust, 19.74× vs C).  
This number reflects the **result of an optimization**, not raw function call performance.

### 2. `structs` — TBAA + LICM/SIMD

At v1.3.0, this was 0.39× vs Rust (2.55× slower).  
Since v1.3.3, attaching TBAA metadata to array element accesses lets LLVM prove non-aliasing, enabling LICM and SLP vectorization (**191 SIMD ops** in `structs`, **136 SIMD ops** in `std_simd`), achieving **1.77× vs Rust** and matching C (0.99×).

### 3. `intloop` — `urem` vs `srem`

ErisScript `--release` takes an unsigned remainder `urem` fast path for non-negative values.  
Rust emits signed `srem`, creating a difference in instruction count (**1.31× vs Rust**, **1.14× vs C**).

### 4. `strings` — Lazy split view

ErisScript's `s.split(...)` uses a lazy split view via `FLAG_LAZY_SPLIT`.  
This data structure strategy differs from eagerly building all slices like Rust's `split().collect::<Vec<_>>()`. The final output matches identically (**1.92× vs Rust**, **1.26× vs C**).

### 5. `sieve` — Slightly ahead on this runner

ErisScript measured `0.2990 ± 0.0006s` vs Rust `0.3121 ± 0.0005s` and C `0.3171 ± 0.0002s` (**1.04× vs Rust**, **1.06× vs C**).

### 6. `hello` — Reference value, not a performance comparison

Since execution takes under 1 ms of startup latency, it is treated as a reference for binary size and startup cost rather than a compute comparison.

---

## Past Version Measurements

| Version | Highlights |
| --- | --- |
| v1.5.0 | Skipped release frame-trace hooks on pure leaf/self-rec fns (`fib(40)` `1.2745s → 0.0070s`, `stage2` codegen `110.7s`), warm cache hit `30–33ms`, early reachability DCE (PR #197), broad 10-workload harness (`std_simd` 136 SIMD ops); 6/6 classic workloads beat `rustc -O` |
| v1.3.3 | 4.36× speedup on `structs` via TBAA optimization (`0.1845s`, 1.73× vs Rust); `fib(40)` `0.0143s` |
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
