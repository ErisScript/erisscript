<div align="center">

# ErisScript

**JavaScript syntax, compiled to native code.**

Statically typed · AOT compiled · Fully self-hosted (v1.2.1 release / All-in-One package / zero Rust)

English | [日本語](README.md)

</div>

## Overview

ErisScript (Eris for short) is a statically typed programming language with JavaScript syntax and ergonomics, designed for native execution via LLVM 18 AOT compilation — no VM, no JIT, no JS engine in between.

- No `any` or `unknown`; every type is resolved at compile time
- No implicit coercion or `undefined`; absence is modeled explicitly with `T?`
- Direct C header `import` (raw pointer access and C calls restricted to `unsafe {}`)
- **Browser WebAssembly target (`--target wasm32`) & Rust-style `.wasm` module imports (`std:wasm`)**
- **Zero-VDOM JSX syntax** desugared directly to chained builder methods (for `wgpu-native` and browser UIs)
- Automatic memory management via reference counting with cycle collection
- Compiler and core runtime are **fully self-hosted in ErisScript**

On Linux x64 (Ubuntu 24.04), `intloop` and `hello` beat both C (`clang-18 -O2`) and Rust (`rustc -O`), while `sieve` (`0.0920s`, `0.0597s` on lower-jitter runs), `strings` (`0.0062s`), and `structs` (`0.0089s`) run within **1.02–1.05× of Rust** (up to **3.25× faster** on `sieve` and **2.1× faster** on `strings` vs `v1.0.2`). On Windows 11, `fib(38)` (`0.1442s`) beats both C and Rust (see [BENCH.md](BENCH.md)).

```ts
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144
```

## Contents

- [Install](#install)
- [Quick Start & CLI](#quick-start--cli)
- [Language Specification](#language-specification)
- [Value Types (`struct`)](#value-types-struct)
- [Calling C Libraries (C Interop)](#calling-c-libraries-c-interop)
- [Generics & Parallelism (`async` / `await`)](#generics--parallelism-async--await)
- [Projects & Packages](#projects--packages)
- [Documentation Index](#documentation-index)
- [Roadmap](#roadmap)

## Install

Download All-in-One packages for your platform from [GitHub Releases](https://github.com/sofia-gros/erisscript/releases/tag/v1.2.1).

- **Windows (x64)**: Run `erisscript-windows-x64-setup.exe` (no admin rights required; installs to `%LOCALAPPDATA%\ErisScript` and updates your user `PATH`)
- **Linux (x64)** / **macOS (arm64, x64)**: Extract the archive and run `./install.sh` (macOS releases are built by an independent workflow so runner queue delays do not block Linux/Windows/Android)
- **Android (Termux)**: Runtime + `std` bundles for `arm64` / `x64` / `x86`

## Quick Start & CLI

```bash
eris --version
eris check hello.ers                   # type-check only
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release arg1 arg2 # build and run immediately
eris fmt --write src/main.ers          # format source code
eris lsp                               # start LSP server (stdio)
eris build app.ers --target wasm32 --release -o app.wasm
```

### Subcommands

| Command | Description |
| --- | --- |
| `eris check <file.ers>` | Resolve modules and run static type checking only |
| `eris build [<file.ers>] [-o <out>]` | Compile to a native binary or Wasm (uses `eris.toml` in the current directory if omitted) |
| `eris run <file.ers> [args...]` | Build to a temporary binary, execute it, and delete it afterwards |
| `eris fmt [--write\|-w] [--check] <files...>` | Canonical formatter (preserves comments, strings, templates, and JSX) |
| `eris lsp` | LSP 3.17 language server over stdio (diagnostics, hover, definition, completion, formatting) |
| `eris pkg resolve [<dir>]` | Resolve `eris.toml` dependencies into the shared store and write `eris.lock` |
| `eris cache <status\|prune\|clear>` | Inspect, prune, or clear the shared cache |
| `eris --version` (`-V`) | Print the compiler version |

### Common Flags & Environment Variables

| Flag / Env Var | Description |
| --- | --- |
| `--debug` / `--release` | Select build mode (debug checks integer overflow with `-O0`; release wraps with `-O3`) |
| `-O0` / `-O1` / `-O2` / `-O3` | Override optimization level only (does not change overflow semantics) |
| `--target <triple>` | Cross-compile or target browser WebAssembly (e.g. `wasm32` / `wasm32-unknown-unknown`) |
| `--link <lib>` / `-L <dir>` | Link an external C library and add a library search path |
| `--emit-ir` (or `--ir`) / `--dump-mir` | Print LLVM IR / MIR to stdout |
| `ERIS_C_INCLUDE` | Extra include directory for `c:` header imports |
| `ERIS_NO_CACHE=1` | Disable build cache |
| `ERIS_BUILD_CACHE` | Override build cache directory |
| `ERIS_HOME` | Override ErisScript home directory (default `~/.eris`) |
| `ERIS_RUNTIME` | Explicitly specify runtime library (`liberis_rt_self.a` / `eris_rt_self.lib`) |
| `ERIS_TIMINGS=1` | Print per-phase build timings |
| `ERIS_VERIFY_IR=1` | Enable LLVM IR verification |
| `ERIS_LANG=ja` (or `--lang ja`) | Localize compiler diagnostics |

> See [docs/build-and-packages.md](docs/build-and-packages.md) for details on build modes, linking, cross-compiling, and package management.

## Language Specification

| Area | ErisScript |
| --- | --- |
| Syntax | JavaScript as-is (TS-style `: type` annotations). Optional semicolons (ASI). **JSX** desugared directly to chained methods |
| Types | Static typing. No `any` / `unknown`. `number` = `float64`, `int` = `int64` |
| Numbers | `int8`–`int128` / `uint8`–`uint128`, `float32` / `float64`, `char32`. Checked overflow in debug, wrapping in release |
| Null | `null` only (no `undefined`). `T?` with `?.` / `??` / `??=` |
| Classes | Fields, methods, `static`, inheritance, interfaces (structural), definite assignment |
| Structs | C-layout value types (inline storage, copy semantics, no refcounting) |
| Generics | Monomorphized functions and classes |
| Functions | Closures and typed higher-order array methods (`map` / `filter` / `reduce`, etc.) |
| Modules | `import` / `export`. Standard library via `std:` specifiers. **Direct `.wasm` imports** |
| Errors | `throw` / `try-catch` and `T?`. Diagnostics include source line, `^` caret, and fix hints |
| Memory | Reference counting (immediate free) + cycle collection |
| Parallelism | `async` / `await` executed across CPU cores |
| C interop | Direct C header `import`; raw pointer access and C calls inside `unsafe {}` only |

Standard library: `std:fs`, `std:path`, `std:io`, `std:os`, `std:process`, `std:time`, `std:json`, `std:test`, `std:c`, `std:encoding`, `std:regex`, `std:channel`, `std:bytes`, `std:crypto`, `std:sync`, `std:ui`, `std:dom`, `std:wasm`, `std:net`, `std:http`, `std:sqlite` (see [std/README.md](std/README.md)).

## Value Types (`struct`)

A `struct` is a **plain-data value type with C-compatible memory layout**. Unlike classes (heap-allocated and reference-counted), structs are stored inline and copied on assignment, making them ideal for numeric code and C interop.

### 1. Definition, Initialization, Methods & `static`

- Constructed with object literals `{ field: value, ... }` (no `new`)
- Fields may declare default values and be omitted at construction
- Inside methods, `this` points to the value's storage, so mutations happen in place

```ts
struct Vec3 {
  x: float64;
  y: float64;
  z: float64;

  lengthSquared(): float64 {
    return this.x * this.x + this.y * this.y + this.z * this.z;
  }

  add(o: Vec3): Vec3 {
    return { x: this.x + o.x, y: this.y + o.y, z: this.z + o.z };
  }

  scale(f: float64): void {
    this.x = this.x * f;
    this.y = this.y * f;
    this.z = this.z * f;
  }

  static zero(): Vec3 {
    return { x: 0, y: 0, z: 0 };
  }
}

struct Rect {
  origin: Vec3;        // structs can be nested
  width: int32;
  height: int32 = 10;  // default value
}

const a: Vec3 = { x: 1, y: 2, z: 3 };
const b: Vec3 = { x: 10, y: 20, z: 30 };
const c = a.add(b);
console.log(c.lengthSquared()); // 1750

const r: Rect = { origin: Vec3.zero(), width: 4 };
console.log(r.height); // 10
```

### 2. Copy Semantics

Assignment copies the value. Mutating one copy leaves the other untouched:

```ts
let d: Vec3 = { x: 1, y: 1, z: 1 };
const e = d;
d.scale(5);
console.log(d.x); // 5
console.log(e.x); // 1 (unchanged)
```

### 3. Arrays (`struct[]`) & Nullable (`struct?`)

- Struct arrays store elements inline using each struct's C-layout size as stride
- `Vec3?` wraps a value type in tagged nullable form

```ts
const arr: Vec3[] = [{ x: 1, y: 0, z: 0 }, { x: 0, y: 1, z: 0 }];
arr[0].scale(3);
console.log(arr[0].x); // 3

const none: Vec3? = null;
console.log(none?.x);  // null
```

Inside `unsafe {}`, you can take the address of a struct with `&v` and read/write fields via `pv.x`.

## Calling C Libraries (C Interop)

Importing with a `c:` specifier instructs the compiler to preprocess the C header (`cc -E -P`), extract `typedef`s, value `struct`s, and `extern` function prototypes, and generate bindings on the fly.

### 1. Calling `libc`

All C calls and raw pointer operations must live inside an `unsafe {}` block.

```ts
import { strlen, strcmp } from "c:string.h";
import { getpid } from "c:unistd.h";
import { printf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc"));       // 11
  console.log(strcmp("abc", "abd") < 0);    // true
  console.log(getpid() > 0);                // true
  // Variadic C functions work with C's default promotions
  printf("n=%d s=%s f=%.1f\n", 42, "eris", 2.5);
}
```

### 2. Raw Pointers, Allocation & Struct Returns

`ptr<T>` supports pointer arithmetic, indexing, dereferencing (`*p`), and address-of (`&v`) on local structs. C structs returned by value (such as `div_t`) are unpacked across the ABI boundary:

```ts
import { malloc, free, div } from "c:stdlib.h";

struct Vec2 { x: int32; y: int32; }

unsafe {
  const buf = malloc(16);
  const p: ptr<int32> = buf;
  p[0] = 111;
  p[1] = 222;
  const q = p + 1;
  console.log(*q); // 222
  *q = 5;
  console.log(p[1]); // 5
  free(buf);

  const d = div(17, 5);
  console.log(d.quot); // 3
  console.log(d.rem);  // 2

  const v: Vec2 = { x: 3, y: 4 };
  const pv = &v;
  pv.y = 40;
  console.log(v.y); // 40
}
```

### 3. String Lifetime Rules & `std:c`

- **Scoped conversion (call duration only)**: Passing an ErisScript `string` directly to a `cstr` parameter creates a NUL-terminated copy valid only for that call; C code must not retain the pointer.
- **Owned conversion (beyond one call)**: Use `toCString()` from `std:c` and release the buffer exactly once with `.free()`.

```ts
import { toCString, fromCString, cstrLength } from "std:c";

const cs = toCString("owned c string");
console.log(cstrLength(cs.ptr));
unsafe {
  console.log(fromCString(cs.ptr));
}
cs.free();
console.log(cs.ptr === null); // true
```

### 4. Linking External C Libraries (e.g. SDL2)

Set `ERIS_C_INCLUDE` when headers live outside standard include paths, and pass `--link <lib>` (with `-L <dir>` if needed) to link:

```ts
import { SDL_Init, SDL_CreateWindow, SDL_DestroyWindow, SDL_Quit, SDL_INIT_VIDEO } from "c:SDL.h";

unsafe {
  if (SDL_Init(SDL_INIT_VIDEO) !== 0) {
    throw new Error("SDL_Init failed");
  }
  const win = SDL_CreateWindow("eris sdl demo", 100, 100, 320, 240, 0);
  if (win === null) {
    throw new Error("SDL_CreateWindow failed");
  }
  SDL_DestroyWindow(win);
  SDL_Quit();
}
```

```bash
eris run examples/sdl_window.ers --link SDL2
# On a headless machine:
SDL_VIDEODRIVER=dummy eris run examples/sdl_window.ers --link SDL2
```

### 5. Calling ErisScript from C (Example)

`examples/export/` contains `mathlib.ers` and `main.c` illustrating how `export function` symbols cross back into C: scalars pass directly, `string` parameters arrive as `const char*`, and `string` return values are `malloc`'d `char*` buffers freed by the caller with `free()`.

## Generics & Parallelism (`async` / `await`)

### Classes & Generics

```ts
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

### Parallelism (`async` / `await`)

```ts
async function totalOf(n: int): int {
  let sum = 0;
  for (let i = 0; i < n; i++) { sum += i; }
  return sum;
}

const parts = await Promise.all([totalOf(100000), totalOf(200000)]);
console.log(parts[0] + parts[1]);
```

## Projects & Packages

Place an `eris.toml` manifest in your project directory. Run `eris pkg resolve` to fetch dependencies into `~/.eris/store/<name>/<version>/`, then run `eris build` with no file argument to build the entry point:

```toml
[package]
name = "app-a"
version = "0.1.0"
main = "src/main.ers"

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
```

A runnable demo lives in `examples/pkg-demo/`.

## Documentation Index

| Document | Contents |
| --- | --- |
| [BENCH.md](BENCH.md) / [BENCH_ja.md](BENCH_ja.md) | Benchmark comparisons against C, Rust, Node.js, and Python |
| [std/README.md](std/README.md) / [std/README_ja.md](std/README_ja.md) | Standard library (`std:*`), built-in globals, and internal native bindings |
| [docs/build-and-packages.md](docs/build-and-packages.md) / [docs/build-and-packages_ja.md](docs/build-and-packages_ja.md) | Build modes, linking, cross-compiling, packages, and caching |
| `examples/` | `libc_demo.ers`, `sdl_window.ers`, `jsx_wgpu_style.ers`, `wgpu_gui_jsx.ers`, `wasm_browser/`, `wasm_import_demo.ers`, `export/`, `pkg-demo/` |

## What's New in v1.2.0

- **Compiler & Runtime Performance (Phases 1 & 4)**: Inter-procedural borrow inference (Rule D), non-escaping class stack allocation (Rule E, **232.9× faster** `new Point()`), LLVM `noalias` return attributes, SSO short-string optimization (`57 ms` for 2M allocations), bounded-step incremental Bacon-Rajan cycle GC (`<= 1 ms` max step latency), and parallel C-header preprocessing. Stripped `hello` binary is **`90.2 KB`** (`< 100 KB` target met, **~48.6× smaller than Rust**)
- **Standard Library Ecosystem (Phase 2)**: Added/expanded `std:bytes`, `std:crypto`, `std:sync` (zero custom syntax), `std:ui` (decoupled zero-VDOM `Signal` & JSX `UiNode`), `std:wasm` (fuel/memory limits & string marshaling), `std:net` (POSIX + Win32), `std:http`, and `std:sqlite`, plus generic class layout and constructor monomorphization fixes
- **Developer Experience & Editor Tooling (Phase 3)**: Added `eris fmt`, `eris lsp` (LSP 3.17 over stdio), VS Code extension (`editors/vscode/`), Zed extension written in ErisScript compiled to Wasm (`editors/zed/`), multi-importer `c:` header merging, and Wasm top-level function exports

## What's New in v1.1.0

- **Browser WebAssembly Target (`--target wasm32`)**: Freestanding C runtime with no WASI dependency (`selfhost/runtime/wasm/rt_wasm.c`), ES module loader for browsers & Node.js (`eris_wasm.js`), and `std:dom`
- **Zero-VDOM JSX Syntax**: Desugars `<Column padding={16}><Text value="Hello" /></Column>` straight into `Column().padding(16).child(Text().value("Hello"))` at parse time (identical AST to hand-written `wgpu-native` / Rust-style fluent chains)
- **Rust-Style `.wasm` Module Imports**: Supports both static `import { add, fib } from "./math.wasm"` and dynamic `std:wasm` (`WasmInstance`), backed by a zero-dependency pure-C11 Wasm MVP interpreter (`wasm_host.c`)
- **Independent macOS Workflow & `@rpath/libLLVM.dylib` Fix**: Moves macOS builds into `.github/workflows/release-macos.yml` and bundles `libLLVM.dylib` + transitive Homebrew dylibs with `-Wl,-rpath,@executable_path/../lib`, `install_name_tool`, and ad-hoc code signing for self-contained All-in-One packages

## Editor Support (VS Code & Zed)

- **VS Code (`editors/vscode/`)**: TextMate syntax highlighting and an `eris lsp` language client extension. Run `cd editors/vscode && npm install`, then press `F5` to launch an Extension Development Host.
- **Zed (`editors/zed/`)**: Zed extension whose Wasm module (`src/lib.ers`) is **written in ErisScript and compiled with `--target wasm32 --release`**. Run `cd editors/zed && ./build.sh` to build `extension.wasm`, then load `editors/zed` via **Install Dev Extension**.
