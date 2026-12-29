# Building ErisScript Programs & Packages

English | [日本語](build-and-packages_ja.md)

## Build Modes

`eris build` compiles in **debug mode** by default and in **release mode** with `--release`:

| Behavior | debug (default) | release (`--release`) |
| --- | --- | --- |
| Integer / shift overflow | **checked** — panics at runtime | **wrapping** (two's complement) |
| Division by zero | panics | panics (both modes) |
| `int` MIN / -1 | panics | wraps (`/` gives MIN, `%` gives 0) |
| Shift amounts | checked — panics if `>=` bit width | masked to bit width |
| LLVM optimization | `-O0` pipeline | `default<O3>` pipeline |

`-O0`–`-O3` override **only the optimization level** and never change arithmetic overflow semantics. `--debug` selects debug mode explicitly (the last of `--release` / `--debug` wins). `eris run` accepts the same flags.

## Linking

### Self-hosted CLI (Windows)

On Windows, the bundled installer ships `bin/lld-link.exe`, `lib/winlibs/eris_win_entry.obj`, and MinGW-w64 import libraries (`libucrt.a`, `libkernel32.a`, `libuser32.a`, `libadvapi32.a`, `libshell32.a`, `libws2_32.a`, `libbcrypt.a`), so no external C toolchain or MSVC installation is required for standalone builds. If the bundled linker is absent, it falls back to `clang`.

### Linux / macOS

On Unix-like platforms, `eris build` invokes `cc` (or `ld.lld` when available in the toolchain) with `-lm -lpthread -ldl`.

External C libraries imported via `c:` headers are linked explicitly with `--link <lib>` and optional `-L <dir>` search paths:

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## Cross-compiling

Passing `--target <triple>` (when targeting a foreign platform) emits an **object file** instead of a linked binary because linking requires that platform's SDK and C runtime files:

```sh
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
```

## Packages & Shared Store

One machine-wide Eris home (`$ERIS_HOME`, default `~/.eris`) serves every project:

```text
~/.eris/store/<name>/<version>/   dependency sources (one copy per name+version)
~/.eris/build-cache/              compiled object cache (overridden via ERIS_BUILD_CACHE)
```

A project is a directory containing an `eris.toml`:

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.0"                   # optional; compiler compatibility notice
main = "src/main.ers"          # optional; probes lib.ers / src/lib.ers / main.ers / src/main.ers

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
widget  = { version = "1.2.0", git = "https://example.com/widget.git", rev = "v1.2.0" }
```

- `import { greet } from "greeter"` resolves to the shared store copy — projects never duplicate dependency sources.
- `eris pkg resolve` populates the store (`path` dependencies refresh when contents change; `git` dependencies clone once) and writes `eris.lock`.
- Running bare `eris build` inside a project directory resolves dependencies and builds the entry point to `<project>/<package name>`.
- `eris cache status | prune | clear` inspects and manages the cache (capped via `ERIS_CACHE_MAX_MB` / `ERIS_CACHE_MAX_BYTES`).
- Set `ERIS_NO_CACHE=1` to bypass the build cache (for example, when measuring cold compile times).

A runnable demonstration lives in `examples/pkg-demo/` (two apps sharing one `greeter` package); `scripts/verify_pkg.sh` verifies sharing end to end.
