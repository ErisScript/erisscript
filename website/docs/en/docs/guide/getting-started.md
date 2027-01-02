---
title: Getting started
description: ErisScript overview, installation, minimal program, project scaffolding, and editor support.
---

# Getting started

ErisScript is a statically typed language that keeps JavaScript / TypeScript syntax and ergonomics while compiling AOT through LLVM 18 to native binaries and WebAssembly — with no VM or JIT. The compiler, standard library, and runtime are all written in ErisScript itself.

## Highlights

- JavaScript syntax as-is (optional semicolons, ASI-compliant, JSX support)
- Strict static typing with no `any`, `unknown`, or `undefined`
- AOT compilation via LLVM 18 (no VM, JIT, or JS engine)
- Direct C header `import` (raw pointer operations only inside `unsafe {}`)
- WebAssembly output (`wasm32` / `wasm32-wasip2`) and direct `.wasm` imports
- Fully self-hosted compiler written in ErisScript
- Official package registry, shared dependency store, and `eris update`

## Good fit / Not a fit

- **Good fit**: teams that want TypeScript-style type safety while shipping native binaries / lower the cost of moving toward C or Rust while keeping JS ergonomics / games, tools, CLI apps, and embedded targets needing predictable performance and small binaries.
- **Not a fit**: projects that rely on dynamic runtime flexibility / those wanting to use the npm ecosystem as-is.

## Installation

All-in-One packages are available from [GitHub Releases](https://github.com/ErisScript/erisscript/releases/tag/v1.5.0). Update an existing install with `eris update @latest`.

| Platform | Method |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe` (no admin required; installs to `%LOCALAPPDATA%\ErisScript`) |
| Linux (x64) | Extract the archive and run `./install.sh` |
| macOS (arm64 / x64) | Extract the archive and run `./install.sh` |
| Android (Termux) | Runtime + `std` bundles for arm64 / x64 / x86 |

::: warning
Linux 32-bit is likely unsupported.
:::

## First program

```ers
function square(value: int): int {
  return value * value;
}

console.log(square(12)); // 144
```

`struct` is a C-layout-compatible value type.

```ers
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

Build and run:

```bash
eris --version
eris check hello.ers          # Type-check only
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release  # Build and run directly
```

## Create a project

`eris new` / `eris init` scaffold a project from a template.

```bash
eris new my-app                      # defaults to the cli template
eris new my-lib --template lib
eris new my-wasm --template wasm
eris init --template http            # scaffold into the current directory
```

Templates: `cli` / `lib` / `wasm` / `http` / `wgpui` / `eriten`. Generated projects build with `eris build` and test with `eris test`.

## Editor support

- **VS Code** (`editors/vscode/`): TextMate syntax highlighting + `eris lsp` client
- **Zed** (`editors/zed/`): extension logic written in ErisScript and compiled to a Wasm Component + `eris lsp`
- Open VSX / Neovim extensions are maintained in [ErisScript/eris-editors](https://github.com/ErisScript/eris-editors).

See [Editors](./editors.md) for details.

## Next steps

- [CLI & flags](./cli.md) — build modes, linking, cross-compilation, Wasm Components, environment variables
- [Language & JSX](./language.md) — types, structs, tuples, destructuring, unions, async, JSX
- [Packages & eris.toml](./packages.md)
- [C / Wasm interop](./interop.md)
- [API reference](../api/index.md) — `std:*`, built-in globals, ecosystem APIs
- [Examples](../examples.md) / [Benchmarks](../benchmarks.md)
