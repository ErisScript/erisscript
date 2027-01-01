---
title: Getting started (v1.3.x archive)
description: ErisScript v1.3.3 quickstart, installation, minimal example, and editor support (previous website archive).
---

# Getting started (v1.3.x archive)

::: warning Archived
This page documents v1.3.x (v1.3.3). See [the v1.4.x documentation](../../guide/getting-started.md) for the latest information.
:::

Keep JavaScript / TypeScript syntax and ergonomics while compiling AOT to native binaries and WebAssembly with no VM or JIT overhead. Faster than JavaScript (Node, Deno, Bun) — the npm ecosystem is not supported.

## Why ErisScript

- Syntax stays nearly identical to JavaScript (optional semicolons, ASI-compliant, JSX support)
- Strict static typing with `any`, `unknown`, and `undefined` removed
- AOT compilation via LLVM 18 (no VM, JIT, or JS engine in between)
- Direct `import` of C headers (raw pointer operations only inside `unsafe {}`)
- WebAssembly output and direct `.wasm` module imports
- Fully self-hosted compiler written in ErisScript itself

## Good fit / Not a fit

- **Good fit**: developers who want TypeScript-style type safety while shipping native binaries / lowering the cost of moving toward C or Rust while keeping JS ergonomics / games, tools, CLI apps, and embedded targets needing predictable performance and small binaries.
- **Not a fit**: projects relying on dynamic runtime flexibility / wanting to reuse the npm ecosystem directly.

## Installation

All-in-One packages are available from [GitHub Releases (v1.3.3)](https://github.com/ErisScript/erisscript/releases/tag/v1.3.3). Update with `eris update @latest`.

| Platform | Method |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe` (no admin required; installs to `%LOCALAPPDATA%\ErisScript`) |
| Linux (x64) | Extract the archive and run `./install.sh` |
| macOS (arm64 / x64) | Extract the archive and run `./install.sh` |
| Android (Termux) | Runtime + `std` bundles for arm64 / x64 / x86 |

## Minimal example & struct example

```ers
// Minimal example
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144

// struct (C-layout-compatible value type)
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

```bash
eris --version
eris check hello.ers          # Type-check only
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release  # Build and run directly
```

## Editor support

- **VS Code** (`editors/vscode/`): TextMate syntax highlighting + `eris lsp` client
- **Zed** (`editors/zed/`): Tree-sitter syntax highlighting / `eris lsp`
- Open VSX / Neovim extensions are maintained in [ErisScript/eris-editors](https://github.com/ErisScript/eris-editors).

## Next steps

- [CLI & flags](./cli.md)
- [Language & JSX](./language.md)
- [Packages & eris.toml](./packages.md)
- [C / Wasm interop](./interop.md)
- [API reference](../api/index.md) — 21 standard modules
- [Examples](../examples.md) / [Benchmarks](../benchmarks.md)
