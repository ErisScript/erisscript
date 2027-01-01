---
title: CLI & flags
description: eris subcommands, build modes, linking, cross-compilation, Wasm Components, and environment variables.
---

# CLI & flags

## Build modes

`eris build` compiles in **debug mode** by default and in **release mode** with `--release`.

| Item | debug (default) | release (`--release`) |
| --- | --- | --- |
| Integer / shift overflow | **Checked** (panics at runtime) | **Wraps** (two's complement) |
| Division by zero | Panics | Panics (both modes) |
| `int` min / -1 | Panics | Wraps |
| Shift amount | Checked (panics if >= bit width) | Masked to bit width |
| LLVM optimization | `-O0` | `default<O3>` |

`-O0`–`-O3` override only the optimization level and do not change integer overflow behavior. If both `--debug` and `--release` are passed, the last one wins. `eris run` accepts the same flags.

## Subcommands

| Command | Description |
| --- | --- |
| `eris check [<file.ers>]` | Module resolution and static type checking (`--lang <en\|ja>`, `--no-config`) |
| `eris build [<file.ers>] [-o <out>]` | Compile to a native binary or Wasm; uses `eris.toml` `main` when no file is given |
| `eris run [<file.ers>] [--] [args...]` | Build and run (temp binary auto-removed) |
| `eris test [<file-or-dir>] [--filter <substr>] [--bench] [--update-snapshots] [--release]` | Discover and run test files |
| `eris wit <path> [--world <name>] [-o <out.ers>] [--check]` | Validate WIT and generate ErisScript bindings |
| `eris fmt [--write\|-w] [--check] <file.ers ...>` | Format code |
| `eris lsp` | LSP 3.17 server (stdio) |
| `eris new <name> [--template <cli\|lib\|wasm\|http\|wgpui\|eriten>]` | Scaffold a new project |
| `eris init [--template <...>]` | Scaffold into the current directory |
| `eris install [-r [eris.toml]] [<pkg>[@ver] \| <git-url> [--name <pkg>] [--rev <rev>]]` | Batch-install from `eris.toml` or install a package from the registry / Git |
| `eris search [<query>]` | Search the official package registry |
| `eris pkg resolve [<dir>]` | Resolve dependencies into the shared store and write `eris.lock` |
| `eris cache <status\|prune\|clear>` | Inspect, prune, or clear the build cache |
| `eris update [@latest \| vX.Y.Z \| --check \| --force \| --dir <path>]` | Update the compiler itself |
| `eris --version` | Print the version |

### Common build flags

`--release|--debug`, `-O0..-O3`, `--target <triple>`, `--cpu <name>`, `--wit <path>`, `--world <name>`, `--zed-api-version <ver>`, `--wasm-custom-section <name=hex>`, `--emit-ir`, `--dump-mir`, `--timings`, `--link <lib>`, `-L <dir>`, `-I <dir>`, `--no-config`.

```bash
eris build app.ers --release -o app
eris build app.ers --release --emit-ir -o app.ll
eris run app.ers --release -- arg1 arg2
```

## Linking

### Windows

The distribution bundles `bin/lld-link.exe`, `lib/winlibs/eris_win_entry.obj`, and MinGW-w64 import libraries (`libucrt.a`, etc.), so standalone builds need no external C toolchain or MSVC. It falls back to `clang` when the bundled linker is missing.

### Linux / macOS

Uses `cc` (or `ld.lld` in the toolchain) and links `-lm -lpthread -ldl`. Specify external C libraries explicitly:

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## Cross-compilation

With `--target <triple>`, target SDKs and C runtimes are not bundled, so compilation stops at an **object file**.

```bash
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
eris build --target wasm32 app.ers --release -o app.wasm
eris build --target wasm32-wasip2 app.ers --release -o app.wasm
```

### Wasm Component Model (WIT) / WASI Preview 2

```bash
# Validate a WIT file or package directory
eris wit path/to/wit --world my-world --check

# Generate ErisScript bindings and Canonical ABI helpers
eris wit path/to/wit --world my-world -o src/wit_bindings.ers

# Build a Wasm Component (optionally with custom sections)
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world my-world --release -o dist/ext.wasm
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world extension --zed-api-version 0.7.0 --release -o extension.wasm
eris build src/lib.ers --target wasm32-wasip2 --wasm-custom-section my:sec=deadbeef --release -o app.wasm
```

The [Zed extension](https://github.com/ErisScript/erisscript/tree/dev/editors/zed) is built this way against the `zed:extension` WIT world.

## Testing

`eris test` discovers and runs test files using the `std:test` assertions.

```bash
eris test
eris test tests/cases/std_datetime.ers --filter parseIso
eris test --bench                  # measure std:test bench() cases
eris test --update-snapshots       # update assertSnapshot golden files
```

## Key environment variables

| Variable | Description |
| --- | --- |
| `ERIS_HOME` | ErisScript home directory (default `~/.eris`) |
| `ERIS_STD_DIR` | Explicit `std/` directory |
| `ERIS_BUILD_CACHE` | Build cache directory |
| `ERIS_NO_CACHE=1` | Disable the build cache |
| `ERIS_C_INCLUDE` | Extra include path for `c:` header imports |
| `ERIS_RUNTIME` | Explicitly specify the runtime library to link |
| `ERIS_WASM_COMPONENT_RUNTIME` | Explicit `liberis_rt_wasm_component.a` for `--target wasm32-wasip2` |
| `ERIS_TIMINGS=1` | Print timing for each compilation phase |
| `ERIS_VERIFY_IR=1` | Enable LLVM IR verification |
| `ERIS_LANG=ja` | Language for diagnostic messages |
