---
title: CLI & flags (v1.3.x archive)
description: ErisScript v1.3.3 CLI subcommands, build modes, linking, cross-compilation, and environment variables (previous website archive).
---

# CLI & flags (v1.3.x archive)

::: warning Archived
This is the v1.3.3 CLI. `eris wit` / `eris new` / `eris init` and `eris test --bench` / `--update-snapshots` were added in v1.4. See [v1.4.x CLI](../../guide/cli.md) for the latest.
:::

## Build modes

`eris build` compiles in **debug mode** by default and **release mode** with `--release`.

| Item | debug (default) | release (`--release`) |
| --- | --- | --- |
| Integer / shift overflow | **Checked** (panics at runtime) | **Wraps** (two's complement) |
| Division by zero | Panics | Panics (both modes) |
| `int` min / -1 | Panics | Wraps |
| Shift amount | Checked (panics if >= bit width) | Masked to bit width |
| LLVM optimization | `-O0` | `default<O3>` |

`-O0`–`-O3` override only the optimization level. If both `--debug` and `--release` are passed, the last one wins. `eris run` accepts the same flags.

## CLI subcommands

| Command | Description |
| --- | --- |
| `eris check [<file.ers>]` | Module resolution and static type checking |
| `eris build [<file.ers>] [-o <out>]` | Compile to native binary / Wasm |
| `eris run [<file.ers>] [args...]` | Build and run (temp binary auto-removed) |
| `eris test [<file-or-dir>] [--filter <substr>] [--release]` | Discover and run test files |
| `eris fmt [--write\|-w] [--check] <file.ers ...>` | Format code |
| `eris lsp` | LSP 3.17 server (stdio) |
| `eris search [<query>]` | Search the official package registry |
| `eris install -r [eris.toml] \| <pkg>[@ver] \| <git-url>` | Batch-install or install a registry / Git package |
| `eris pkg resolve [<dir>]` | Resolve dependencies into the shared store and write `eris.lock` |
| `eris cache <status\|prune\|clear>` | Inspect, prune, or clear the build cache |
| `eris update [@latest \| vX.Y.Z]` | Update the compiler itself |
| `eris --version` | Print the version |

## Linking

- **Windows**: bundles `bin/lld-link.exe`, `lib/winlibs/eris_win_entry.obj`, and MinGW-w64 import libraries (`libucrt.a`, etc.) so standalone builds need no external C toolchain or MSVC (falls back to `clang` if missing).
- **Linux / macOS**: uses `cc` (or `ld.lld`) and links `-lm -lpthread -ldl`. Specify external C libraries with `--link <lib>` and `-L <dir>`.

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## Cross-compilation

With `--target <triple>`, target SDKs and C runtimes are not bundled, so compilation stops at an object file.

```bash
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
eris build --target wasm32 app.ers --release -o app.wasm
```

## Key environment variables

| Variable | Description |
| --- | --- |
| `ERIS_HOME` | ErisScript home directory (default `~/.eris`) |
| `ERIS_BUILD_CACHE` | Build cache directory |
| `ERIS_NO_CACHE=1` | Disable the build cache |
| `ERIS_C_INCLUDE` | Extra include path when importing `c:` headers |
| `ERIS_RUNTIME` | Explicitly specify the runtime library to link |
| `ERIS_TIMINGS=1` | Print timing for each compilation phase |
| `ERIS_VERIFY_IR=1` | Enable LLVM IR verification |
| `ERIS_LANG=ja` | Language for diagnostic messages |
