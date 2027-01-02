# Build and Package Management

English | [日本語](build-and-packages_ja.md)

## Build Modes

`eris build` compiles in **debug mode** by default, and in **release mode** when `--release` is specified.

| Item | debug (default) | release (`--release`) |
| --- | --- | --- |
| Integer / shift overflow | **Checked** (panics at runtime) | **Wraps** (two's complement) |
| Division by zero | Panics | Panics (both modes) |
| `int` min / -1 | Panics | Wraps |
| Shift amount | Checked (panics if >= bit width) | Masked to bit width |
| LLVM optimization | `-O0` | `default<O3>` |

`-O0`–`-O3` override **only the optimization level**; they do not change integer overflow behavior.  
If both `--debug` and `--release` are passed, the last one wins.

`eris run` accepts the same flags.

---

## Linking

### Windows

Distribution packages bundle the following so you can build standalone without an external C toolchain or MSVC:

- `bin/lld-link.exe`
- `lib/winlibs/eris_win_entry.obj`
- MinGW-w64 import libraries (`libucrt.a`, etc.)

If the bundled linker is not found, it falls back to `clang`.

### Linux / macOS

Uses `cc` (or `ld.lld` in the toolchain) and links `-lm -lpthread -ldl`.

The Linux (x64) All-in-One package bundles LLVM together with its full dependency closure (libxml2 / libzstd / libffi / libedit / libtinfo / libbsd / libmd). It requires glibc 2.34 or newer (Ubuntu 22.04 / Debian 12 / RHEL 9 or equivalent). Release CI builds on Ubuntu 22.04, verifies at packaging time that no dependency resolves outside the bundle (beyond the base-system set) and that no bundled file exceeds this GLIBC floor, and smoke-tests inside clean Ubuntu 22.04 and Debian 12 containers.

Specify external C libraries explicitly with `--link <lib>` and, when needed, `-L <dir>`.

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

---

## Cross-Compilation

When `--target <triple>` is specified, the target platform's SDK and C runtime are not bundled, so compilation stops at outputting an **object file**.

```bash
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
eris build --target wasm32 app.ers --release -o app.wasm
eris build --target wasm32-wasip2 app.ers --release -o app.wasm
```

### Wasm Component Model (WIT) & WASI Preview 2 (`v1.4.0`)

```bash
# Parse and validate a WIT file or package directory
eris wit path/to/wit --world my-world --check

# Generate ErisScript bindings and Canonical ABI helpers
eris wit path/to/wit --world my-world -o src/wit_bindings.ers

# Build a Wasm Component (optionally embedding a custom section such as zed:api-version)
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world my-world --release -o dist/ext.wasm
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world extension --zed-api-version 0.7.0 --release -o extension.wasm
eris build src/lib.ers --target wasm32-wasip2 --wasm-custom-section my:sec=deadbeef --release -o app.wasm
```

---

## Packages and Shared Store

A single Eris home (`$ERIS_HOME`, default `~/.eris`) is shared across the entire machine.

```text
~/.eris/store/<name>/<version>/   # Dependency source (1 copy per name+version)
~/.eris/build-cache/              # Object cache (configurable via ERIS_BUILD_CACHE)
```

### Example `eris.toml`

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.0"                   # Optional (for compatibility notices)
main = "src/main.ers"          # Defaults to searching lib.ers / src/lib.ers / main.ers / src/main.ers

[build]
out = "dist/app"
release = true
# target = "wasm32"            # or "wasm32-wasip2" for Wasm Components
# wit = "wit"
# world = "extension"
# zed_api_version = "0.7.0"
# cpu = "native"
# opt_level = 3
# link = ["wgpu_native"]
# link_dirs = ["/path/to/lib"]
# include_dirs = ["/path/to/include"]
# timings = true

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
widget  = { version = "1.2.0", git = "https://example.com/widget.git", rev = "v1.2.0" }
```

### Key Behavior

- `import { greet } from "greeter"` references the copy in the shared store (dependency source is not duplicated per project)
- `eris pkg resolve` fetches dependencies into the store and generates `eris.lock`
- Running `eris build` with no arguments inside a project directory resolves dependencies and builds
- `eris cache status | prune | clear` inspects, prunes, or clears the cache
- Use `ERIS_NO_CACHE=1` when measuring cold builds

A working demo is available in `examples/pkg-demo/`.

---

## Key Environment Variables

| Variable | Description |
| --- | --- |
| `ERIS_HOME` | ErisScript home directory (default `~/.eris`) |
| `ERIS_BUILD_CACHE` | Build cache storage directory |
| `ERIS_NO_CACHE=1` | Disable the build cache |
| `ERIS_C_INCLUDE` | Extra include path when importing `c:` headers |
| `ERIS_RUNTIME` | Explicitly specify the runtime library to link |
| `ERIS_WASM_COMPONENT_RUNTIME` | Explicitly specify `liberis_rt_wasm_component.a` for `--target wasm32-wasip2` |
| `ERIS_TIMINGS=1` | Print timing for each compilation phase |
| `ERIS_VERIFY_IR=1` | Enable LLVM IR verification |
| `ERIS_LANG=ja` | Language for diagnostic messages |

---

## Related Commands

| Command | Description |
| --- | --- |
| `eris pkg resolve [<dir>]` | Resolve dependencies into the shared store and generate `eris.lock` |
| `eris cache status` | Check cache status |
| `eris cache prune` | Prune old cache entries |
| `eris cache clear` | Delete all cached files |
| `eris install -r [eris.toml]` | Batch-install dependencies from `eris.toml` |
| `eris install <pkg>[@ver]` | Install an individual package from the registry |
| `eris search [query]` | Search the official registry |
| `eris update [@latest \| vX.Y.Z]` | Update the compiler itself |
