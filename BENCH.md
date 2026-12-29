# Benchmarks

English | [日本語](BENCH_ja.md)

Measured with self-hosted ErisScript (`eris build --release`, `ERIS_NO_CACHE=1` for compile time, median of 5 runs / 10 runs for `hello`, Windows 11, 2026-12-29).

## Execution Time (s, lower is better)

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
