<div align="center">

# ErisScript

**JavaScript syntax, compiled to native code.**

Statically typed · AOT compiled · Fully self-hosted (v1.0.0 / zero Rust)

English | [日本語](README.md)

</div>

## Overview

ErisScript (Eris for short) is a statically typed programming language with JavaScript syntax and ergonomics, designed for native execution via LLVM 18 AOT compilation — no VM, no JIT, no JS engine in between.

- No `any` or `unknown`; every type is resolved at compile time
- No implicit coercion or `undefined`; absence is modeled explicitly with `T?`
- Direct C header `import` (raw pointer operations restricted to `unsafe {}`)
- Automatic memory management via reference counting with cycle collection
- Compiler and core runtime are **fully self-hosted in ErisScript**

Measured on the same machine (Windows 11), fib(38) (0.1442s) beats both C (clang -O2) and Rust (rustc -O). intloop, structs, and hello match C/Rust-class performance, and sieve is ~2.3× faster than Node.js. Compile times hover around 0.2s with ~226 KB release binaries.

```ts
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144
```

## Install (v1.0.0)

Download packages for your platform from [GitHub Releases](https://www.google.com/search?q=https%3A%2F%2Fgithub.com%2Fsofia-gros%2Ferisscript%2Freleases%2Ftag%2Fv1.0.0).

- **Windows (x64)**: Run `erisscript-windows-x64-setup.exe` (no admin rights required; installs to `%LOCALAPPDATA%\ErisScript` and updates your user `PATH`)
- **Linux (x64)** / **macOS (arm64, x64)**: Extract the archive and run `./install.sh`
- **Android (Termux)**: Runtime + `std` bundles for `arm64` / `x64` / `x86`

### Quick Start

```bash
eris --version
eris build hello.ers --release -o hello
./hello
```

Useful flags & environment variables:
- `--debug` / `--release` / `-O0`–`-O3` (optimization level)
- `ERIS_NO_CACHE=1` (disable build `.obj` cache) / `ERIS_BUILD_CACHE` (override cache directory)
- `ERIS_TIMINGS=1` (print per-phase build timings) / `ERIS_VERIFY_IR=1` (enable LLVM IR verification)
- `--lang ja` (localize compiler diagnostics to Japanese)

## Language Specification

| Area | ErisScript |
| --- | --- |
| Syntax | JavaScript as-is (TS-style `: type` annotations). Optional semicolons (ASI) |
| Types | Static typing. No `any` / `unknown`. `number` = `float64`, `int` = `int64` |
| Numbers | `int8`–`int128` / `uint8`–`uint128`, `float32/64`, `char32`. Checked overflow in debug, wrapping in release |
| Null | `null` only (no `undefined`). `T?` with `?.` / `??` / `??=` |
| Classes | Fields, methods, `static`, inheritance, interfaces (structural), definite assignment |
| Structs | C-layout value types (inline storage, copy semantics, no refcounting) |
| Generics | Monomorphized functions and classes |
| Functions | Closures and typed higher-order array methods (`map` / `filter` / `reduce`, etc.) |
| Modules | `import` / `export`. Standard library via `std:` specifiers (e.g., `std:fs`) |
| Errors | `throw` / `try-catch` and `T?`. Diagnostics include source line, `^` caret, and fix hints |
| Memory | Reference counting (immediate free) + cycle collection |
| Parallelism | `async` / `await` executed across CPU cores |
| C interop | Direct C header `import`; raw pointer access inside `unsafe {}` only |

Standard library: `std:fs`, `std:path`, `std:io`, `std:os`, `std:process`, `std:time`, `std:json`, `std:test`, `std:regex`, `std:channel`, typed `JSON.parse<T>`, and `Math`.

## Examples

### Classes & Generics
```js
class Stack<T> {
  items: T[] = [];
  push(item: T): void { this.items.push(item); }
  pop(): T? { return this.items.pop(); }
}

const s = new Stack<int>();
s.push(10);
s.push(20);
console.log(s.pop() ?? -1); // 20
console.log(s.pop() ?? -1); // 10
console.log(s.pop() ?? -1); // -1
```

### Value Types (`struct`) & Parallelism (`async`)
```js
struct Vec3 { x: float64; y: float64; z: float64; }

async function totalOf(n: int): int {
  let sum = 0;
  for (let i = 0; i < n; i++) { sum += i; }
  return sum;
}

const parts = await Promise.all([totalOf(100000), totalOf(200000)]);
console.log(parts[0] + parts[1]);
```

### C Library Interop (SDL)
```js
import { SDL_Init, SDL_CreateWindow, SDL_DestroyWindow, SDL_Quit, SDL_INIT_VIDEO } from "c:SDL.h";

unsafe {
  SDL_Init(SDL_INIT_VIDEO);
  const win = SDL_CreateWindow("hello", 100, 100, 640, 480, 0);
  // ...
  SDL_DestroyWindow(win);
  SDL_Quit();
}
```

## Benchmarks

See [BENCH.md](./BENCH.md) for execution time, compile time, and binary size comparisons against Rust, C, Node.js, and Python.

## Roadmap (Post-v1.0.0)

- **Phase 1: WebAssembly** — browser-targeted wasm compilation and browser-API runtime (no WASI)
- **Phase 2: JSX syntax** — zero-VDOM chained builder desugaring (produces the exact same AST as hand-written method chains for both browser UI and `wgpu-native` GUIs)
