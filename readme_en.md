<div align="center">

<img src="docs/images/erisscript-icon.png" alt="ErisScript" width="112" />

# ErisScript

**Keep the feel of JavaScript, get native performance and predictability.**

Statically typed · AOT-compiled · Fully self-hosted
Faster than JavaScript (Node, Deno, Bun) (Node.js ecosystem not supported)

English | [日本語](README.md)

</div>

## Why ErisScript

You don't want to give up JavaScript / TypeScript syntax and ergonomics.  
Yet in the end, you want a native binary without VM or JIT overhead.

ErisScript is built for that.

- Syntax stays nearly identical to JavaScript (optional semicolons, ASI-compliant, JSX support)
- Strict static typing with `any`, `unknown`, and `undefined` removed
- AOT compilation via LLVM 18 (no VM, JIT, or JS engine in between)
- Direct `import` of C headers (raw pointer operations only inside `unsafe {}`)
- WebAssembly output and direct `.wasm` module imports
- Fully self-hosted compiler written in ErisScript itself

**Good fit for**

- Developers who want TypeScript-style type safety while shipping native binaries
- Developers lowering the cost of moving toward C / Rust while keeping JavaScript ergonomics
- Games, tools, CLI apps, and embedded targets where predictable performance and small binaries matter

**Not a fit for**

- Projects that rely on dynamic runtime flexibility
- Projects that want to reuse the massive existing JS ecosystem (npm packages) directly

---

## Features

| Area | Details |
| --- | --- |
| Syntax | JavaScript as-is. Type annotations use `: Type`. JSX lowers directly to chained methods without a virtual DOM |
| Types | Statically typed. No `any` / `unknown`. `number` = `float64`, `int` = `int64` |
| null | No `undefined`. `null` is handled safely via `T?` and `?.` / `??` |
| Value types | `struct` is a C-layout-compatible value type (inline storage, copy semantics) |
| Memory | Reference counting + adaptive cycle collection |
| Concurrency | `async` / `await` running across multiple cores |
| C interop | Direct `import` of C headers. Raw pointers and C calls allowed only inside `unsafe {}` |
| Output | Native binary / WebAssembly (`--target wasm32` / `--target wasm32-wasip2` WIT Component) |

Standard library: `std:fs` `std:path` `std:io` `std:os` `std:process` `std:time` `std:json` `std:test` `std:c` `std:encoding` `std:regex` `std:channel` `std:bytes` `std:crypto` `std:sync` `std:ui` `std:dom` `std:wasm` `std:net` `std:http` `std:sqlite`  
See [std/README.md](std/README.md) for details.

---

## Quick Start

```bash
# After installation
eris --version
eris check hello.ers          # Type-check only
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release  # Build and run directly
```

Minimal example:

```ts
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144
```

`struct` example (C-layout-compatible value type):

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
}

const a: Vec3 = { x: 1, y: 2, z: 3 };
const b: Vec3 = { x: 10, y: 20, z: 30 };
console.log(a.add(b).lengthSquared()); // 1750
```

C interop example:

```ts
import { strlen, printf } from "c:string.h";
import { printf as cprintf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  cprintf("n=%d s=%s\n", 42, "eris");
}
```

JSX (no virtual DOM; lowers directly to chained methods):

```ts
<Window title="ErisScript" width={960} height={600}>
  <Card padding={18} bg="#162033" radius={12}>
    <Text text="Hello" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="Build" bg="#F43F5E" />
  </Card>
</Window>
```

---

## Installation

All-in-One packages are available from [GitHub Releases](https://github.com/ErisScript/erisscript/releases).

| Platform | Method |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe` (no admin required, installs to `%LOCALAPPDATA%\ErisScript`) |
| Linux (x64) | Extract the archive and run `./install.sh` |
| macOS (arm64 / x64) | Extract the archive and run `./install.sh` |
| Android (Termux) | Runtime + `std` bundles for arm64 / x64 / x86 |

Update an existing installation: `eris update @latest`

Linux (x64) requirement: glibc 2.38 or newer (Ubuntu 23.10 / 24.04 or later, or an equivalent distribution). The LLVM libraries the compiler uses, including their dependencies (libedit / libtinfo and friends), are all bundled in the package, so there is nothing extra to install.

---

## CLI Overview

| Command | Description |
| --- | --- |
| `eris check [<file.ers>]` | Module resolution and static type checking |
| `eris build [<file.ers>] [-o <out>]` | Compile to native binary / Wasm |
| `eris run [<file.ers>] [args...]` | Build and run (temporary binary is automatically removed) |
| `eris fmt [--write] <files...>` | Format code |
| `eris lsp` | LSP 3.17 server (stdio) |
| `eris wit <path> [--world <name>] [-o <out.ers>] [--check]` | Validate WIT and generate ErisScript bindings |
| `eris search [query]` | Search the official package registry |
| `eris install ...` | Fetch dependencies / install from the registry |
| `eris update [@latest \| vX.Y.Z]` | Update the compiler itself |

Common flags: `--release` / `--debug` / `-O0`–`-O3` / `--target <triple>` / `--wit <path>` / `--world <name>` / `--zed-api-version <ver>` / `--link <lib>` / `-L` / `-I`

See [docs/build-and-packages.md](docs/build-and-packages.md) for details.

---

## Project Management

Adding an `eris.toml` automates dependency resolution and builds.

```toml
[package]
name = "app-a"
version = "0.1.0"
main = "src/main.ers"

[build]
out = "dist/app"
release = true

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
```

```bash
eris pkg resolve          # Fetch dependencies into the shared store and generate eris.lock
eris build                # Build using eris.toml without specifying a file argument
```

---

## Documentation

| Document | Contents |
| --- | --- |
| [BENCH.md](BENCH.md) | Benchmark results, methodology, and technical notes |
| [std/README.md](std/README.md) | Standard library specification |
| [docs/build-and-packages.md](docs/build-and-packages.md) | Build modes, linking, cross-compilation, and package management |
| [examples/](examples/) | wgpu UI / SDL / Wasm / C interop / package demos, etc. |

---

## About Benchmarks

Current code generation quality on small microbenchmarks is published in [BENCH.md](BENCH.md).

**Note**: This is not a claim that ErisScript beats Rust / C on every workload.  
In particular, the `fib` number does not mean "function calls are many times faster"; it is the result of 1-level inlining of pure self-recursion combined with LLVM CSE rewriting the recurrence. See BENCH for details.

---

## Editor Support

- **VS Code** (`editors/vscode/`): TextMate syntax highlighting + `eris lsp` client
- **Zed** (`editors/zed/`): Extension logic written in ErisScript itself and compiled to Wasm

---

## Contributors / Special Thanks

<!-- CONTRIBUTORS:START -->
<p>
  <a href="https://about.last2014.com"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/last2014-en-dark.svg" /><img src="docs/images/contributors/last2014-en-light.svg" width="380" alt="Last2014 (@last2014) — Add Feat &amp; Enhance &amp; Bug Fix" /></picture></a>
  <a href="https://github.com/sofia-gros"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/gh-sofia-gros-en-dark.svg" /><img src="docs/images/contributors/gh-sofia-gros-en-light.svg" width="380" alt="sofia-gros (@sofia-gros) — Creator &amp; Maintainer" /></picture></a>
</p>
<!-- CONTRIBUTORS:END -->

<sub>GitHub contributors are synced automatically via GitHub Actions. Non-GitHub contributors (Misskey / Forgejo, etc.) are registered in <a href="contributors.json"><code>contributors.json</code></a> and rendered in the same card format.</sub>

---

## License

- **Source code & documentation**: [Apache License, Version 2.0](LICENSE)
- **Official ErisScript image assets** (`docs/images/erisscript-icon.svg`, `docs/images/erisscript-icon.png`, `docs/images/wgpu_ui_demo.png`): [MIT License](docs/images/LICENSE) (the MIT license notice is also embedded inside each image file's header/metadata)
  - *Note*: Contributor images (avatars/cards) under `docs/images/contributors/` are excluded and remain the property of their respective owners.
