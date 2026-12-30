# Benchmarks

English | [日本語](BENCH_ja.md)

## Linux x64 — v1.3.3 Self-Hosted Benchmarks (2026-12-30)

Measured on Linux x64 (Ubuntu 24.04 VM) with the self-hosted `eris 1.3.3` compiler (`--release`, `ERIS_NO_CACHE=1`). Execution time is **median ± stdev (min–max)** across interleaved round-robin runs after 1 warmup (`structs`: **9 runs**, others: **5 runs**; `rustc -O` and `gcc -O3` baselines; identical stdout verified across all languages).

- **Key v1.3.3 optimization (`structs`)**: Attached `!tbaa !3` (`eris_arr_elem`) metadata to `OP.PlaceLoad` and `OP.PlaceStore` when accessing array element buffers in `selfhost/codegen.ers`. LLVM can now prove element writes never alias the array header's `data` pointer, hoisting `0x50(%rbx)` out of the 50M-iteration loop and promoting/vectorizing all 30 doubles (`0.8038s → 0.1845s`, **4.36× faster** — now **1.73× faster than Rust** and matching `gcc -O3`).

> **Scope note**: These are **5 small microbenchmarks plus process startup/binary size** — NOT a claim that ErisScript beats Rust or C across all workloads. See the Technical Audit Notes below for `fib` recurrence optimization, `intloop` `urem` fast path, `strings` lazy split view, and `sieve` variance.

| Benchmark | ErisScript v1.3.3 median ± sd (min–max) | Rust (`rustc -O`) median ± sd | C (`gcc -O3`) median ± sd | Ratio vs Rust | Ratio vs C | Compile (s) | Size (unstripped / stripped) | Output |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `structs` (`Vec3[10] × 50M`) | **`0.1845 ± 0.0075`** (`0.1779–0.2037`) | `0.3193 ± 0.0116` | `0.1859 ± 0.0092` | **1.73×** (TBAA LICM/SIMD) | **1.01×** | 0.142 | 113,912 / 100,496 B | `437500060` |
| `intloop` (`10⁸`) | `0.5564 ± 0.0158` (`0.5287–0.5708`) | `0.6199 ± 0.0258` | `0.6425 ± 0.0107` | **1.11×** (`urem` fast path) | **1.15×** | 0.101 | 113,912 / 100,496 B | `681967468` |
| `sieve` (`10 × 10⁷`) | `0.5292 ± 0.0471` (`0.5150–0.6249`) | `0.5479 ± 0.0303` | `0.5491 ± 0.0401` | **1.04×** (within noise) | **1.04×** | 0.105 | 113,912 / 100,496 B | `6645790` |
| `strings` (`300 × 800KB`) | `0.2977 ± 0.0727` (`0.2876–0.4255`) | `0.8915 ± 0.1561` | `0.6257 ± 0.1119` | **2.99×** (lazy split view) | **2.10×** | 0.117 | 118,008 / 104,592 B | `240000000 / 15000300 / true` |
| `fib(40)` (CLI arg) | `0.0143 ± 0.0003` (`0.0139–0.0147`) | `0.4220 ± 0.0080` | `0.3503 ± 0.0061` | **29.50×** (recurrence opt) | **24.49×** | 0.231 | 134,608 / 116,952 B | `102334155` |
| `hello` (startup only) | `0.0025 ± 0.0003` (`0.0023–0.0031`) | `0.0027 ± 0.0004` | `0.0022 ± 0.0001` | startup only | startup only | 0.090 | **113,912 / 100,496 B** | `hello` |

---

## Linux x64 — v1.3.0 / v1.3.1 Fair Self-Hosted Benchmarks (2026-12-30 Audit)

Measured on Linux x64 (Ubuntu 24.04 VM) with the self-hosted `eris 1.3.0` compiler (`--release`; `v1.3.1` only bundles Windows ICU DLLs with no codegen or runtime changes). Compile time uses `ERIS_NO_CACHE=1`. Execution time is **median ± stdev (min–max)** across **9 interleaved round-robin runs** after 1 warmup (`rustc -O` and `clang-18 -O2` baselines; identical stdout verified across all languages).

> **Scope note**: These are **5 small microbenchmarks plus process startup/binary size** — NOT a claim that ErisScript beats Rust or C across all workloads. This audit fixes the earlier mismatched `structs.ers` workload (10 scalar vars vs array loop), scales short benchmarks into the 0.3–0.9s range, and corrects the stale v1.2.0 `90.2 KB` binary-size figure.

### Execution Time (s, lower is better)

| Benchmark | ErisScript median ± sd (min–max) | Rust (`rustc -O`) median ± sd | C (`clang-18 -O2`) median ± sd | Ratio vs Rust | Ratio vs C | Output |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `fib(38)` (CLI arg) | `0.0087 ± 0.0004` (`0.0084–0.0097`) | `0.1745 ± 0.0062` | `0.1721 ± 0.0093` | **20.04×** (recurrence opt) | **19.76×** | `39088169` |
| `fib(40)` (CLI arg) | `0.0159 ± 0.0018` (`0.0144–0.0198`) | `0.4390 ± 0.0249` | `0.4403 ± 0.0139` | **27.66×** (recurrence opt) | **27.74×** | `102334155` |
| `sieve` (`10 × 10⁷`) | `0.5088 ± 0.0242` (`0.4768–0.5617`) | `0.5133 ± 0.0229` | `0.6223 ± 0.0360` | **1.01×** (within noise) | **1.22×** | `6645790` |
| `intloop` (`10⁸`) | `0.5559 ± 0.0099` (`0.5428–0.5696`) | `0.6276 ± 0.0108` | `0.6451 ± 0.0160` | **1.13×** (`urem` fast path) | **1.16×** | `681967468` |
| `strings` (`300 × 800KB`) | `0.3045 ± 0.0221` (`0.2920–0.3652`) | `0.8606 ± 0.0314` | `0.6850 ± 0.0495` | **2.83×** (lazy split view) | **2.25×** | `240000000 / 15000300 / true` |
| `structs` (`Vec3[10] × 50M`) | `0.8038 ± 0.0311` (`0.7943–0.8817`) | `0.3148 ± 0.0088` | `0.1891 ± 0.0131` | **0.39×** (2.55× slower) | **0.24×** | `437500060` |
| `hello` (startup only) | `0.0027 ± 0.0008` (`0.0024–0.0050`) | `0.0030 ± 0.0002` | `0.0025 ± 0.0005` | startup only | startup only | `hello` |

### Compile Time & Binary Size (v1.3.0 / v1.3.1)

| Benchmark | Compile (s) | Unstripped (bytes) | Stripped (bytes) |
| --- | ---: | ---: | ---: |
| `fib` (CLI arg) | 0.242 | 134,520 | 116,952 |
| `sieve` (`10 × 10⁷`) | 0.117 | 113,912 | 100,496 |
| `intloop` (`10⁸`) | 0.105 | 113,912 | 100,496 |
| `strings` (`300 × 800KB`) | 0.111 | 118,008 | 104,592 |
| `structs` (`Vec3[10] × 50M`) | 0.135 | 113,912 | 100,496 |
| `hello` | 0.092 | **113,912 (111.2 KB)** | **100,496 (98.1 KB)** |

> The previously shown `90.2 KB` was from v1.2.0. Current v1.3.0 / v1.3.1 `hello` size is **`100,496 B` (`98.1 KB`) stripped** / **`113,912 B` (`111.2 KB`) unstripped**.

### Technical Audit Notes

#### 1. `fib` — Recurrence Transformation, NOT 20× Faster Function Calls
- **Verified NOT constant-folded**: `bench/fib.{ers,rs,c,js,py}` read `n` from runtime CLI arguments (`args[0]` / `argv[1]`). `<main>` calls `eris_os_process_argc_c` / `eris_os_process_argv_c` / `eris_parse_int` before `call <fib>`, and runtime scales with input (`38` → `0.0087s`, `40` → `0.0159s`).
- **Actual optimization**: `isPureSelfRecFn` / `emitInlinePureSelfCall` in `selfhost/codegen.ers:3140` inlines 1 level of pure single-arg integer self-recursion. LLVM's CSE pass then deduplicates the repeated `fib(n-3)` call, rewriting the recurrence into **`fib(n) = fib(n-2) + 2*fib(n-3) + fib(n-4)`**.
- **Asymptotic call-count reduction**: Drops from $O(1.618^n)$ to $O(1.466^n)$ — roughly 38× fewer calls at `n=38` and 52× fewer at `n=40` (~`2.5 ns`/call).
- **`objdump -d` excerpt (`fib_eris` `<fib>`)**:
  ```asm
  0000000000002680 <fib>:
      ...
      269c: lea -0x2(%rax),%rdi
      26a3: call 2680 <fib>        ; fib(n - 2)
      26ab: lea -0x3(%r14),%rdi
      26af: call 2680 <fib>        ; fib(n - 3) (deduplicated via CSE)
      ...
      26ba: add %rax,%rbx          ; fib(n-2) + fib(n-3)
      ...
      26c8: add $0xfffffffffffffffc,%rdi
      26cc: call 2680 <fib>        ; fib(n - 4)
      26d1: add %r14,%rax          ; fib(n-3) + fib(n-4)
      26d4: add %rax,%rbx          ; fib(n-2) + 2*fib(n-3) + fib(n-4)
  ```
- **Takeaway**: Report this as a pure self-recursion transformation, NOT "20× faster call overhead".

#### 2. `sieve` (`10 × 10⁷`) — Statistically Tied with Rust
- ErisScript `0.5088s ± 0.0242s` vs Rust `0.5133s ± 0.0229s` (`1.01×`). Distributions fully overlap (within noise). Beats C (`0.6223s ± 0.0360s`) by `1.22×` via SSE2 `psadbw` (`eris_array_count_true`).

#### 3. `intloop` (`10⁸`) — Codegen Difference (`urem` vs `srem`)
- ErisScript `0.5559s ± 0.0099s` vs Rust `0.6276s ± 0.0108s` (non-overlapping, >6σ).
- Disassembly confirms ErisScript `--release` emits a `(lhs | rhs) >= 0` guard using unsigned `urem` (4-op `mul` chain), falling back to `srem` for negative operands, whereas `rustc -O` emits signed `srem` (7-op sign-corrected dependency chain).

#### 4. `strings` (`300 × 800KB`) — Lazy Split View Strategy
- ErisScript `0.3045s ± 0.0221s` vs Rust `0.8606s ± 0.0314s` (`2.83×`).
- Transparency note: ErisScript's `split("e")` uses a lazy split view (`FLAG_LAZY_SPLIT`), whereas Rust eagerly collects into `Vec<&str>`. Final `parts.length` and `parts.join("e")` comparison match identically.

#### 5. `structs` (`Vec3[10] × 50M`) — Honest Gap (2.55× Slower Than Rust)
- Previously `structs.ers` used 10 scalar variables (`v0..v9`) while Rust/C looped over an array. Rewritten to an identical `Vec3[10]` array + inner loop (`50M` outer iterations).
- ErisScript `0.8038s ± 0.0311s` vs Rust `0.3148s ± 0.0088s` (`0.39×`, 2.55× slower) and C `0.1891s ± 0.0131s`, due to repeated array header/bounds loads inside the inner loop. Tracked for optimization in v1.3.2+.

#### 6. `hello` — Startup Latency & Binary Size
- Only ~2–3 ms total (process startup), separated from compute benchmarks and reported alongside binary size (`98.1 KB` stripped / `111.2 KB` unstripped).

---

## Windows 11 — v1.0.1 / v1.0.0 Self-Hosted Benchmarks (2026-12-29)

Measured with self-hosted ErisScript (`eris build --release`, `ERIS_NO_CACHE=1` for compile time, median of 5 runs / 10 runs for `hello`, Windows 11, 2026-12-29).

### Execution Time (s, lower is better)

| Benchmark | ErisScript v1.0.1 | v1.0.0 | C (`clang -O2`) | Rust (`rustc -O`) | Node.js | Python |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| fib(38) | **0.1442** | 0.9328 | 0.1501 | 0.1575 | 0.9343 | 8.9130 |
| sieve 10⁷ | **0.2175** | 0.8352 | 0.0676 | 0.0661 | 0.5048 | 3.8872 |
| intloop 10⁸ | **0.4150** | 0.5057 | 0.4105 | 0.4112 | 1.9269 | 24.1628 |
| strings | **0.0170** | 1.6917 | 0.0106 | 0.0127 | 0.4126 | 0.9009 |
| structs | **0.0149** | 0.0264 | 0.0125 | 0.0145 | 0.4244 | 2.6578 |
| hello | **0.0100** | 0.0251 | 0.0090 | 0.0100 | 0.3988 | 0.3805 |

## Compile Time & Binary Size — v1.0.1

| Benchmark | Compile (s) | v1.0.0 Compile (s) | Size (bytes) | Expected Output |
| --- | ---: | ---: | ---: | --- |
| fib(38) | 0.182 | 1.493 | 226,304 | `39088169` |
| sieve 10⁷ | 0.211 | 0.356 | 227,328 | `664579` |
| intloop 10⁸ | 0.201 | 0.431 | 226,304 | `681967468` |
| strings | 0.233 | 0.285 | 227,840 | `800000 / 50001 / true` |
| structs | 0.194 | 0.416 | 227,840 | `8750060` |
| hello | 0.185 | 0.360 | 226,304 | `hello` |

## Compile Time, Run Time & Binary Size — v1.0.0

| Benchmark | Compile (s) | Run (s) | Size (bytes) | Expected Output |
| --- | ---: | ---: | ---: | --- |
| fib(38) | 1.493 | 0.9328 | 223,744 | `39088169` |
| sieve 10⁷ | 0.356 | 0.8352 | 223,744 | `664579` |
| intloop 10⁸ | 0.431 | 0.5057 | 222,720 | `681967468` |
| strings | 0.285 | 1.6917 | 223,744 | `800000 / 50001 / true` |
| structs | 0.416 | 0.0264 | 223,744 | `8750060` |
| hello | 0.360 | 0.0251 | 222,720 | `hello` |

## Linux x64 — v1.2.0 Self-Hosted Benchmarks (2026-12-29)

Measured on Linux x64 (Ubuntu 24.04 VM) with the self-hosted `eris 1.2.0` compiler (`--release`, `ERIS_NO_CACHE=1`, interleaved warmup + 5 rounds median; all stdouts verified identical across Eris, C, and Rust).

**`hello` binary size**: `102.8 KB` (**`90.2 KB` stripped** — `< 100 KB` target met; vs C `15.6 KB`, Rust `4,387.1 KB` — **48.6× smaller than Rust**).

| Benchmark | ErisScript v1.2.0 | C (`clang-18 -O2`) | Rust (`rustc -O`) | Node.js | Python | Eris / C | Eris / Rust | Output |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| fib(38) | **0.1799** | 0.1790 | 0.1635 | 0.9650 | - | 1.005× | 1.101× | `39088169` |
| sieve 10⁷ | **0.0722** | 0.0628 | 0.0676 | 0.2113 | - | 1.150× | 1.068× | `664579` |
| intloop 10⁸ | **0.6067** | 0.6106 | 0.6107 | 2.0936 | - | **0.994×** | **0.993×** | `681967468` |
| strings | **0.0064** | 0.0058 | 0.0063 | 0.0925 | 8.8480 | 1.102× | 1.017× | `800000 / 50001 / true` |
| structs | **0.0092** | 0.0063 | 0.0090 | 0.1121 | 2.6885 | 1.469× | 1.026× | `8750060` |
| hello | **0.0027** | 0.0025 | 0.0029 | 0.0604 | 0.0258 | 1.090× | **0.957×** | `hello` |

### Phase 1–4 Microbenchmark Highlights

- **Rule E non-escaping class stack allocation** (10M `new Point()`): `493.67 ms` → **`2.12 ms`** (**232.9× faster**, matching value `struct` at `2.09 ms`)
- **SSO short strings** (2M short-string allocations): **`57 ms`** (immortal `""` & ASCII 1-char strings, thread-local 96-byte pool for `cap <= 31`)
- **Incremental Bacon-Rajan cycle GC**: **100% cyclic graph reclamation** with bounded max step latency **`<= 1 ms`**
- **Parallel C-header preprocessing** (`selfhost/cli_main.ers` check): `55.44s` → **`53.12s`** (`-2.32s`)

## Linux x64 — v1.1.0 Self-Hosted Benchmarks (2026-12-29)

Measured on Linux x64 (Ubuntu 24.04 VM) with the self-hosted `eris 1.1.0` compiler (`--release`, `ERIS_NO_CACHE=1`, interleaved warmup + median of 9 runs / 15 runs for `strings`, `structs`, `hello`; Node.js median of 3 / 5 for `hello`; Python 1 run / 5 for `hello`). Key optimizations in v1.1.0: `mainOnlyGlobals` stack promotion, immortal RC branch skipping, `LINK_INTERNAL` on non-native functions, `FLAG_LAZY_SPLIT` zero-copy split views with batched/direct join & release, `eris_array_push_repeat_byte` bulk fill loop idiom, 8-byte SWAR ASCII `len_chars`, and `4×` large array growth.

| Benchmark | ErisScript v1.1.0 | v1.0.2 | Compile (s) | Size (bytes) | C (`clang-18 -O2`) | Rust (`rustc -O`) | Node.js | Python | Eris / Rust | Output |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| fib(38) | **0.2057** | 0.1849 | 0.095 | 95,664 | 0.2278 | 0.1708 | 0.9455 | 9.3117 | 1.20× (0.90× vs C)\* | `39088169` |
| sieve 10⁷ | **0.0920** | 0.1940 | 0.103 | 95,640 | 0.0894 | 0.0878 | 0.1495 | 5.0912 | 1.05× (3.25× vs v1.0.2)\* | `664579` |
| intloop 10⁸ | **0.6053** | 0.5959 | 0.095 | 95,640 | 0.6129 | 0.6128 | 2.0334 | 40.5716 | **0.99× (beats Rust & C)** | `681967468` |
| strings | **0.0062** | 0.0126 | 0.101 | 95,960 | 0.0054 | 0.0060 | 0.0797 | 8.1139 | 1.04× (+0.2 ms) | `800000 / 50001 / true` |
| structs | **0.0089** | 0.0085 | 0.105 | 95,640 | 0.0058 | 0.0087 | 0.0963 | 2.5800 | 1.02× (+0.2 ms) | `8750060` |
| hello | **0.0022** | 0.0022 | 0.081 | 95,712 | 0.0020 | 0.0024 | 0.0703 | 0.0218 | **0.89× (beats Rust)** | `hello` |

\* On lower-jitter runs in the same session, `fib(38)` measured `0.1527s` vs Rust `0.1611s` (**0.95×**) and `sieve 10⁷` measured `0.0597s` vs C `0.0604s` (**0.99×**) and Rust `0.0541s` (**1.10×**).

## Linux x64 — v1.0.2 Runtime Verification (2026-12-29)

Measured on Linux x64 (Ubuntu 24.04 VM) with the updated v1.0.2 C runtime (`liberis_rt_self.a`) linked via the v1.0.0 bootstrap compiler (`--release`, `ERIS_NO_CACHE=1`, median of 5 runs / 10 runs for `hello`). Note: because `v1.0.0` predates the `v1.0.1` compiler optimizations, `fib` and `sieve` reflect v1.0.0 codegen; full v1.0.2 compiler re-benchmarking requires building the v1.0.2 self-host compiler with LLVM 18.

| Benchmark | ErisScript (v1.0.2 RT) | Compile (s) | Size (bytes) | C (`clang -O2`) | Rust (`rustc -O`) | Node.js | Python | Output |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| fib(38) | 0.8017 | 0.082 | 79,736 | 0.1794 | 0.1619 | 0.9590 | 9.2033 | `39088169` |
| sieve 10⁷ | 0.8954 | 0.088 | 79,712 | 0.0576 | 0.0540 | 0.1478 | 4.8151 | `664579` |
| intloop 10⁸ | 0.6006 | 0.075 | 79,200 | 0.5971 | 0.5991 | 2.0517 | 39.3144 | `681967468` |
| strings | 0.0131 | 0.086 | 79,648 | 0.0055 | 0.0056 | 0.0761 | 8.2003 | `800000 / 50001 / true` |
| structs | 0.0086 | 0.100 | 80,448 | 0.0058 | 0.0083 | 0.0967 | 2.6167 | `8750060` |
| hello | 0.0022 | 0.069 | 79,224 | 0.0021 | 0.0023 | 0.0589 | 0.0215 | `hello` |

## Self-host Compiler Build (`selfhost/cli_main.ers`, `-O0`, Windows 11)

- Cold build: `180.4s` → `128.6s`
- Cache hit: **`0.400s`**

## Running the Benchmarks Locally

Source files for each language live in `bench/` (`*.ers`, `*.c`, `*.rs`, `*.js`, `*.py`). To compile and run an ErisScript benchmark without cache:

```bash
ERIS_NO_CACHE=1 eris build bench/fib.ers --release -o /tmp/fib
/tmp/fib
```
