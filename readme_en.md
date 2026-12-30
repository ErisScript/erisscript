<div align="center">

<img src="docs/images/erisscript-icon.png" alt="ErisScript" width="112" />

# ErisScript

**JavaScript syntax, compiled to native code.**

Statically typed · AOT compiled · Fully self-hosted (v1.3.3 / All-in-One package / zero Rust)

English | [日本語](README.md)

</div>

## Overview

ErisScript (Eris for short) is a statically typed programming language with JavaScript syntax and ergonomics, designed for native execution via LLVM 18 AOT compilation — no VM, no JIT, no JS engine in between.

- No `any` or `unknown`; every type is resolved at compile time
- No implicit coercion or `undefined`; absence is modeled explicitly with `T?`
- Direct C header `import` (raw pointer access and C calls restricted to `unsafe {}`)
- **Browser WebAssembly target (`--target wasm32`) & Rust-style `.wasm` module imports (`std:wasm`)**
- **Zero-VDOM JSX syntax** desugared directly to chained builder methods (for `std:ui` + `wgpu-native` and browser UIs)
- **Official package registry** ([`ErisScript/eris-registry`](https://erisscript.github.io/#registry)), `eris install`, `eris search`, `eris update` (auto-detects custom install dirs & `--dir`), `eris test`, and transitive `eris.toml` `[build]` flags & `c_sources` compilation
- Automatic memory management via reference counting with adaptive cycle collection (Linux memory leaks fixed)
- Compiler and core runtime are **fully self-hosted in ErisScript + minimal C11 runtime** (zero remaining Rust runtime code)

### v1.3.3 Microbenchmarks (Linux x64)

| Benchmark | ErisScript median ± sd | Rust (`rustc -O`) | C (`gcc -O3`) | Ratio vs Rust (notes) |
| --- | ---: | ---: | ---: | --- |
| `structs` (`Vec3[10] × 50M`) | **`0.1845 ± 0.0075s`** | `0.3193s` | `0.1859s` | **1.73×** (TBAA LICM/SIMD, matches C — `0.8038s → 0.1845s`) |
| `intloop` (`10⁸`) | `0.5564 ± 0.0158s` | `0.6199s` | `0.6425s` | **1.11×** (`urem` fast path vs `srem`) |
| `sieve` (`10 × 10⁷`) | `0.5292 ± 0.0471s` | `0.5479s` | `0.5491s` | **1.04×** (within noise, tied with Rust/C) |
| `strings` (`300 × 800KB`) | `0.2977 ± 0.0727s` | `0.8915s` | `0.6257s` | **2.99×** (lazy split view `FLAG_LAZY_SPLIT`) |
| `fib(40)` (CLI arg) | `0.0143 ± 0.0003s` | `0.4220s` | `0.3503s` | **29.50×** (1-level self-rec inline + CSE recurrence opt) |
| `hello` (startup / size) | `0.0025 ± 0.0003s` | `0.0027s` | `0.0022s` | **`98.1 KB` stripped / `111.2 KB` unstripped** |

> Interleaved round-robin runs covering **5 small microbenchmarks plus startup/size** (`structs`: 9 runs, others: 5 runs) — NOT a claim of universal superiority over Rust or C. See [BENCH.md](BENCH.md) for `objdump -d` proof, stdev, min–max, and methodology.

### `std:ui` + `wgpu-native` GUI Demo (JSX & Chained Methods)

<p align="center">
  <img src="docs/images/wgpu_ui_demo.png" alt="ErisScript std:ui + wgpu-native Dashboard" width="760" />
</p>

`examples/wgpu_ui_app.ers` builds the exact same dashboard twice using `std:ui` — once with **JSX** and once with **fluent chained methods** — asserts `renderToString(jsx) === renderToString(chained)` at runtime, renders it offscreen on a real `wgpu-native` device (Vulkan / WGSL SDF shader), and saves the PNG with a pure ErisScript PNG encoder.

```ts
// JSX syntax (desugared directly to chained methods at parse time — zero VDOM)
<Window title="ErisScript v1.3.1" width={960} height={600} padding={20} gap={12}>
  <Card padding={18} gap={10} bg="#162033" radius={12}>
    <Text text="ErisScript v1.3.1" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="eris build --release" bg="#F43F5E" />
  </Card>
</Window>

// Chained-method syntax (produces the EXACT same UiNode tree)
Window().title("ErisScript v1.3.1").width(960).height(600).padding(20).gap(12)
  .child(
    Card().padding(18).gap(10).bg("#162033").radius(12)
      .child(Text().text("ErisScript v1.3.1").fontSize(22).color("#F8FAFC"))
      .child(Button().width(196).height(38).text("eris build --release").bg("#F43F5E"))
  );
```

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
- [Release Notes](#whats-new-in-v130)

## Install

Download All-in-One packages for your platform from [GitHub Releases](https://github.com/ErisScript/erisscript/releases) (upgrade existing installs anytime with `eris update @latest`).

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
eris search http                       # search official registry
eris install -r eris.toml              # install all deps from eris.toml
eris install mypkg@1.0.0               # install a package from the registry
eris update --check                    # check for newer releases (@latest / vX.Y.Z / --force)
```

### Subcommands

| Command | Description |
| --- | --- |
| `eris check [<file.ers>]` | Resolve modules and run static type checking only (defaults to `eris.toml`) |
| `eris build [<file.ers>] [-o <out>]` | Compile to a native binary or Wasm (reads `[package]` / `[build]` from `eris.toml` when omitted) |
| `eris run [<file.ers>] [args...]` | Build to a temporary binary, execute it, and delete it afterwards |
| `eris fmt [--write\|-w] [--check] <files...>` | Canonical formatter (preserves comments, strings, templates, and JSX) |
| `eris lsp` | LSP 3.17 language server over stdio (diagnostics, hover, definition, completion, formatting) |
| `eris search [query]` | Search the official package registry (`ErisScript/eris-registry`) |
| `eris install [-r [eris.toml] \| <pkg>[@ver] \| <git-url>]` | Install deps from `eris.toml`, the registry, or a Git URL (with `sha256` verification) |
| `eris update [@latest \| vX.Y.Z \| --check \| --force]` | Check or self-update the ErisScript compiler from GitHub Releases |
| `eris pkg resolve [<dir>]` | Resolve `eris.toml` dependencies into the shared store and write `eris.lock` |
| `eris cache <status\|prune\|clear>` | Inspect, prune, or clear the shared cache |
| `eris --version` (`-V`) | Print the compiler version |

### Common Flags & Environment Variables

| Flag / Env Var | Description |
| --- | --- |
| `--debug` / `--release` | Select build mode (debug checks integer overflow with `-O0`; release wraps with `-O3`) |
| `-O0` / `-O1` / `-O2` / `-O3` | Override optimization level only (does not change overflow semantics) |
| `--target <triple>` | Cross-compile or target browser WebAssembly (e.g. `wasm32` / `wasm32-unknown-unknown`) |
| `--cpu <name>` | Specify LLVM target CPU (e.g. `native`) |
| `--link <lib>` / `-L <dir>` / `-I <dir>` | Link external C library, add library search path, or add C header include dir |
| `--timings` / `--no-config` | Print per-phase build timings / ignore `[build]` section in `eris.toml` |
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

[build]
out = "dist/app"
release = true
# target = "wasm32"
# cpu = "native"
# opt_level = 3
# link = ["wgpu_native"]
# link_dirs = ["/path/to/lib"]
# include_dirs = ["/path/to/include"]
# timings = true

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
| `examples/` | `wgpu_ui_app.ers`, `wgpu_gui_jsx.ers`, `jsx_wgpu_style.ers`, `libc_demo.ers`, `sdl_window.ers`, `wasm_browser/`, `wasm_import_demo.ers`, `export/`, `pkg-demo/` |

## What's New in v1.3.0

- **Compiler Optimizations & Fair Benchmark Audit**: Added 1-level pure self-recursion inlining + LLVM CSE (`fib` recurrence rewrite `O(1.618^n) → O(1.466^n)`), global-counter `tryGenBoolCountLoop` + SSE2 `psadbw` `eris_array_count_true` (`sieve` tied with Rust, `1.22×` vs C), non-negative `urem` fast path in `--release` (`intloop` `1.13×` vs Rust), and lazy split views (`strings` `2.83×` vs Rust). Fair `structs` (`Vec3[10] × 50M`) is honestly tracked at `0.39×` vs Rust in [BENCH.md](BENCH.md)
- **Linux Memory Leak Fix & Zero Rust Leftovers**: Hardened RC ownership across `codegen.ers` and `rt_abi.c`, fixed `eris_array_slice` heap/nullable retention, added non-destructive `emitReleaseTempsFrom` and `for`-init temp release in `mir_lower.ers`, and added adaptive cycle-collector threshold (`g_cc_threshold`) eliminating $O(N^2)$ thrashing. Removed remaining Rust `runtime/` and obsolete Rust-only scripts
- **Real `std:ui` + `wgpu-native` App & Brand Icon**: `examples/wgpu_ui_app.ers` asserts JSX / chained-method equivalence, renders via Vulkan / WGSL SDF shaders, and exports `docs/images/wgpu_ui_demo.png` with a pure ErisScript PNG writer. Added pink-red JS-style icon (`docs/images/erisscript-icon.png`)
- **Official Package Registry & CLI Upgrades**: Launched [`ErisScript/eris-registry`](https://erisscript.github.io/#registry) (PR validation CI + GitHub Pages search portal), `eris search`, `eris install` / `eris install -r [eris.toml]` / `eris install <pkg>[@ver]` (with `sha256` verification), `eris update [@latest | vX.Y.Z | --check | --force]`, and full `eris.toml` `[build]` support (`-I`, `--cpu`, `--timings`, `--no-config`, fileless builds)
- **JS Prototype Extensions**: Added `String.{trimStart, trimEnd, repeat, padStart, padEnd, lastIndexOf}` and `Array.{isEmpty, reverse, fill, concat}` (native & Wasm32)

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
