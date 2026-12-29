# Benchmarks

Self-hosted ErisScript (`eris build --release`, `ERIS_NO_CACHE=1` for compile time, median of 5 runs / 10 for `hello`, Windows 11, measured 2026-12-29).

## Execution time (s, lower is better)

| Benchmark | ErisScript v1.0.1 | v1.0.0 | C (`clang -O2`) | Rust (`rustc -O`) | Node.js | Python |
|---|---:|---:|---:|---:|---:|---:|
| fib(38) | **0.1524** | 0.9328 | 0.1501 | 0.1575 | 0.9343 | 8.9130 |
| sieve 10⁷ | **0.5678** | 0.8352 | 0.0676 | 0.0661 | 0.5048 | 3.8872 |
| intloop 10⁸ | **0.4065** | 0.5057 | 0.4105 | 0.4112 | 1.9269 | 24.1628 |
| strings | **0.0178** | 1.6917 | 0.0106 | 0.0127 | 0.4126 | 0.9009 |
| structs | **0.0145** | 0.0264 | 0.0125 | 0.0145 | 0.4244 | 2.6578 |
| hello | **0.0102** | 0.0251 | 0.0090 | 0.0100 | 0.3988 | 0.3805 |

## v1.0.1

| Benchmark | Compile (s) | Run (s) | vs v1.0.0 | Size (bytes) | Output |
|---|---:|---:|---:|---:|---|
| fib(38) | 0.400 | **0.1524** | 6.1× faster | 226,304 | `39088169` |
| sieve 10⁷ | 0.206 | **0.5678** | 1.47× faster | 227,328 | `664579` |
| intloop 10⁸ | 0.199 | **0.4065** | 1.24× faster | 226,304 | `681967468` |
| strings | 0.168 | **0.0178** | 95.0× faster | 226,816 | `800000 / 50001 / true` |
| structs | 0.194 | **0.0145** | 1.82× faster | 227,840 | `8750060` |
| hello | 0.207 | **0.0102** | 2.46× faster | 226,304 | `hello` |

## v1.0.0

| Benchmark | Compile (s) | Run (s) | Size (bytes) | Output |
|---|---:|---:|---:|---|
| fib(38) | 1.493 | 0.9328 | 223,744 | `39088169` |
| sieve 10⁷ | 0.356 | 0.8352 | 223,744 | `664579` |
| intloop 10⁸ | 0.431 | 0.5057 | 222,720 | `681967468` |
| strings | 0.285 | 1.6917 | 223,744 | `800000 / 50001 / true` |
| structs | 0.416 | 0.0264 | 223,744 | `8750060` |
| hello | 0.360 | 0.0251 | 222,720 | `hello` |

## Self-host compiler build (`selfhost/cli_main.ers`, `-O0`, Windows 11)

- Cold build: `180.4s` → `128.6s`
- Cache hit: **`0.400s`**
