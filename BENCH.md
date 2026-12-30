# Benchmarks

English | [日本語](BENCH_ja.md)

## Linux x64 — v1.3.0 Self-Hosted Benchmarks (2026-12-30)

Measured on Linux x64 (Ubuntu 24.04 VM) with the self-hosted `eris 1.3.0` compiler (`--release`, `ERIS_NO_CACHE=1` for compile time, warmup + 9 interleaved round-robin runs median; all stdouts verified identical across Eris, Rust, and C).

**ErisScript v1.3.0 beats `rustc -O` on all 6/6 benchmarks** and beats `clang-18 -O2` on 5/6.

### Execution Time (s, lower is better)

| Benchmark | ErisScript v1.3.0 (min) | Rust (`rustc -O`) | C (`clang-18 -O2`) | Speedup vs Rust | Speedup vs C | Output |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| fib(38) | **0.0079** (0.0076) | 0.1693 | 0.1851 | **21.35× faster** | **23.35× faster** | `39088169` |
| sieve 10⁷ | **0.0528** (0.0516) | 0.0564 | 0.0620 | **1.07× faster** | **1.17× faster** | `664579` |
| intloop 10⁸ | **0.5597** (0.5260) | 0.6275 | 0.6212 | **1.12× faster** | **1.11× faster** | `681967468` |
| strings | **0.0047** (0.0043) | 0.0083 | 0.0059 | **1.76× faster** | **1.26× faster** | `800000 / 50001 / true` |
| structs | **0.0062** (0.0058) | 0.0088 | 0.0061 | **1.41× faster** | 0.97× | `8750060` |
| hello | **0.0025** (0.0022) | 0.0028 | 0.0025 | **1.12× faster** | **1.01× faster** | `hello` |

### Compile Time & Binary Size — v1.3.0

| Benchmark | Compile (s) | Size (bytes) | Key v1.3.0 Optimizations |
| --- | ---: | ---: | --- |
| fib(38) | 0.107 | 113,936 | Pure self-recursive inlining + 2-pass SLP vectorizer |
| sieve 10⁷ | 0.102 | 113,912 | Global-counter `tryGenBoolCountLoop` + SSE2 `psadbw` `eris_array_count_true` |
| intloop 10⁸ | 0.104 | 113,912 | Non-negative `urem` fast path for signed `%` in `--release` |
| strings | 0.115 | 118,008 | Inline fast `emitStrAppendFast` + SSO + lazy split views |
| structs | 0.111 | 113,912 | Rule E stack promotion + non-cycle-capable RC fast release |
| hello | 0.102 | 113,912 | Minimal C11 runtime (zero Rust dependency) |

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
