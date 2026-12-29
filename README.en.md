<div align="center">

# ErisScript

**JavaScript syntax, compiled to native code.**

English | [日本語](README.md)

</div>

## Overview

ErisScript (Eris for short) is a statically typed language whose syntax and handling are exactly JavaScript's, while its types and internal behavior are redesigned for native execution. It AOT-compiles straight to machine code — no VM, no JIT, no JS engine in between. It does not aim for compatibility with existing JS libraries. In return, every type is fixed at compile time, there is no `any`, and C libraries can be called directly from their headers.

```ts
function square(value: int): int {
  return value * value
}
console.log(square(12))  // 144
```

## Purpose

- Take JavaScript's ergonomics outside the browser and the JS engine: a language for writing desktop apps, tools, and games in JS style and shipping them as a single native binary
- Drop JavaScript's liabilities up front — implicit type coercion, the `undefined`/`null` duality, dynamic typing that blocks optimization — so programs run fast and predictably
- End with the compiler written in ErisScript itself (self-hosting), proving the language's maturity by that fact

## Language specification

| Area | ErisScript |
| --- | --- |
| Syntax | JavaScript as-is (type annotations in TS style, `: type`). Semicolons are optional (statement boundaries follow the JS ASI rules). No notation is imported from other languages |
| Types | Static typing. No `any` / `unknown`. Types are inferred; when inference cannot decide, it is a compile error. Every type has two names, a precise one and a JS one (`number` = `float64`, `int` = `int64`) |
| Numbers | All integer widths (`int8`–`int128` / `uint8`–`uint128`), `float32/64`, `char32`. Integer division truncates; overflow is checked in debug builds and wraps in release builds (the Rust rule) |
| Null | `null` only (no `undefined`); absence is the type `T?`. `?.` / `??` / `??=` keep their JS form and apply to `T?` only |
| Classes | Fields, methods, constructors, `static`, inheritance, interfaces (structural conformance), definite-assignment checking (an unassigned field is a compile error) |
| Structs | C-layout value types: inline storage, copy semantics, no reference counting. Imported C structs take this form |
| Generics | Monomorphized functions and classes (instantiated per used type) |
| Functions | Closures with shared capture; typed higher-order array methods (`map` / `filter` / `reduce` and friends) |
| Modules | `import` / `export`. The standard library is pulled in with `std:` specifiers such as `std:fs` |
| Errors | `throw` / `try-catch` and `T?` only (no Result type). Exceptions carry their throw site and call stack. Compile errors show the source line, a `^` underline, and a fix hint, in your language (`--lang ja`) |
| Memory | Reference counting with immediate release, plus a small collector for reference cycles only. The programmer writes nothing |
| Parallelism | Plain `async` / `await`, executed across cores by the runtime. Only variables shared across tasks pay for automatic race protection |
| C interop | C headers are imported directly (parsed with libclang). Pointers and raw memory exist only inside `unsafe {}`. ErisScript functions can also be exported for C to call |

Standard library: `std:fs`, `std:path`, `std:io`, `std:os`, `std:process`, `std:time`, `std:json`, `std:test`, `std:regex`, `std:channel`, typed `JSON.parse<T>`, and a complete `Math`.

## Examples

FizzBuzz:

```js
for (let i = 1; i <= 100; i++) {
  if (i % 15 === 0) {
    console.log("FizzBuzz");
  } else if (i % 3 === 0) {
    console.log("Fizz");
  } else if (i % 5 === 0) {
    console.log("Buzz");
  } else {
    console.log(i);
  }
}
```

Classes and generics:

```js
class Stack<T> {
  items: T[] = [];
  push(item: T): void { this.items.push(item); }
  pop(): T? { return this.items.pop(); }
}

const s = new Stack<int>();
s.push(10);
s.push(20);
console.log(s.pop() ?? -1);  // 20
console.log(s.pop() ?? -1);  // 10
console.log(s.pop() ?? -1);  // -1 (empty means null, so ?? gives the default)
```

Array callbacks and exceptions:

```js
const nums = [1, 2, 3, 4];
const doubled = nums.map(x => x * 2);        // [2, 4, 6, 8]
const total = nums.filter(x => x > 1).reduce((a, b) => a + b, 0);  // 9

try {
  throw new Error("kaboom");
} catch (e) {
  console.log(e.message);  // kaboom
  console.log(e.stack);    // a column of at ... (file:line)
}
```

Value types (struct) and parallelism (async):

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

Importing a C library (SDL):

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

Measured execution and compile times against Rust, C, and Node.js are in [BENCH.md](BENCH.md) (currently Phase 10.5 figures; re-measurement with the `v1.0.0` self-hosted compiler pending).

## Self-Hosting & Zero-Rust (v1.0.0)

The ErisScript compiler and core runtime are **fully self-hosted**. As of `v1.0.0`, the Rust bootstrap compiler (`compiler/`) has been removed; both CI and releases build purely with ErisScript.

- **Bootstrap seed**: prebuilt `v1.0.0` binaries on GitHub Releases (all subsequent releases compile with ErisScript itself)
- **Windows support**: `stage1` → `stage2` → `stage3` self-host verified. Distributed with an Inno Setup installer (`erisscript-windows-x64-setup.exe`, no admin rights required, installs to `%LOCALAPPDATA%\ErisScript`)
- **Linux verification**: `stage1_nr == stage2_nr` bit-for-bit identical (`sha256: 76773dbf6b695d957a8fef62c48b7578c21fa24e4bf30b5a0a0a0987f6ad59e6`, `5.7M`), `0` Rust symbols, `tests/cases/*.ers` **80 / 80** exact match
- **Optimization & caching**: `-O0`–`-O3` (`--debug` / `--release`), `LLVMCodeGenLevelNone` fast codegen at `-O0`, and a content-addressed `.obj` build cache (`ERIS_NO_CACHE=1` to disable, `ERIS_BUILD_CACHE` to override path)
  - Windows 11 self-host timings (`selfhost/cli_main.ers`, `-O0`): `180.4s` → `128.6s` (cold) → **`400ms` (cache hit, 451×)**
- **Diagnostics & profiling**: cross-platform crash handler (`ERIS_NO_CRASH_HANDLER=1` to disable), `ERIS_TIMINGS=1`, `ERIS_VERIFY_IR=1`

```bash
# 1. Build the self-hosted C ABI runtime archive (cc -O2 -Wall, zero warnings)
./selfhost/runtime/build.sh

# 2. Build and verify the self-hosted compiler (example: Linux / LLVM-18)
eris build selfhost/cli_main.ers --link LLVM-18 --release -o /tmp/eris_stage1
/tmp/eris_stage1 build selfhost/cli_main.ers --link LLVM-18 --release -o /tmp/eris_stage2
sha256sum /tmp/eris_stage1 /tmp/eris_stage2
```

Windows (PowerShell):
```powershell
# Build eris_rt_self.lib
.\selfhost\runtime\build_win.ps1

# Self-compile (example: LLVM-18 + Windows SDK UCRT)
$llvmDir = "A:\Tools\llvm-18\Library"
$ucrt = (Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Include" -Directory | Sort-Object Name -Descending | Select-Object -First 1).FullName + "\ucrt"
$env:PATH = "$llvmDir\bin;$env:PATH"
$env:ERIS_C_INCLUDE = "$PWD\selfhost;$llvmDir\include;$ucrt"
$env:ERIS_RUNTIME = "$PWD\selfhost\runtime\build\eris_rt_self.lib"
eris build selfhost/cli_main.ers --release -L "$llvmDir\lib" --link LLVM-C -o .\eris_next.exe
```
