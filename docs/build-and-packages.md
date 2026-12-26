# Building ErisScript programs (Phase 10)

## Build modes

`eris build` compiles in **debug mode** by default and in
**release mode** with `--release`:

| | debug (default) | release (`--release`) |
|---|---|---|
| Integer overflow / shift overflow | **checked** — panics at runtime | **wrapping** (two's complement), per the language's Rust-style overflow rule |
| Division by zero | panics | panics (in both modes) |
| `int` MIN / -1 | panics | wraps (`/` gives MIN, `%` gives 0) |
| Shift amounts | checked — panic if >= bit width | masked to the bit width |
| LLVM optimization | none (`-O0` pipeline) | `default<O3>` pass pipeline |

`-O0` … `-O3` (attached, as in `-O2`, or as a separate argument)
override **only the optimization level**; they never change the
arithmetic semantics. `--debug` selects debug mode explicitly; the
last of `--release` / `--debug` wins. `eris run` accepts the same
flags.

## Linking: no C compiler required

`eris build` links with **LLVM's `ld.lld`** (found via `ERIS_LLD`,
the LLVM 18 installation, or `PATH`). Only `eris` + LLVM are
needed — no `gcc`/`cc` in the loop, including for programs that
import libc or SDL through the Phase 9 C interop. The ELF link
passes the C runtime startup files (`Scrt1.o`/`crti.o`/`crtn.o`),
the dynamic linker path, and the system library directories
directly to `ld.lld`, plus `libgcc_s` (the Rust runtime's unwind
symbols resolve from the file itself, not `-lgcc_s`, whose
unversioned symlink only ships with gcc).

Fallbacks: if `ld.lld` cannot be found or the link fails, `eris`
prints a note and retries with `cc`. `ERIS_LINKER=cc` (or
`--linker cc`) forces the `cc` route; `--linker lld` makes an lld
failure fatal instead of falling back.

## Cross-compiling

`eris build --target <triple>` emits an **object file** for the
target instead of a linked binary:

```sh
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
```

The boundary: **linking** for a foreign target needs that
platform's SDK (Windows SDK import libraries, a macOS sysroot,
the target's C runtime files). Eris does not bundle those, so
foreign links stop at the object file with a note on stderr.
`eris run` rejects `--target`.

## Packages: the shared store (SPEC section 9)

One machine-wide Eris home (`$ERIS_HOME`, default `~/.eris`)
serves every project:

```text
~/.eris/store/<name>/<version>/   dependency sources — ONE copy
                                  per (name, version), machine-wide
~/.eris/cache/<key>/              whole-program build cache
```

A project is a directory with an `eris.toml`:

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "0.1"                   # optional; the ErisScript version
                               # this package was made for (see the
                               # compatibility notice below)
main = "src/main.ers"          # optional; lib.ers / src/lib.ers /
                               # main.ers / src/main.ers are probed

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
widget  = { version = "1.2.0", git = "https://example.com/widget.git", rev = "v1.2.0" }
```

- `import { greet } from "greeter"` resolves to the store copy.
  Projects never hold copies of their dependencies.
- A package may declare the ErisScript version it was made for
  with `eris = "0.1"` in its `[package]` table (version
  definitions live only in `eris.toml` — there is no separate
  version file). At resolve time, if a dependency's declared
  version differs from the compiler's in major.minor, a notice
  is printed — e.g. `notice: package "widget" was made for
  ErisScript 0.2, you have 0.1 — check compatibility`. It is a
  notice only: resolution and builds always proceed. Packages
  that declare nothing stay silent, and patch-level differences
  do not trigger the notice.
- `eris pkg resolve` populates the store (a `path` source is
  copied once and refreshed only when its contents change; a
  `git` source is cloned once) and writes `eris.lock`.
- A bare `eris build` inside a project builds its entry point to
  `<project>/<package name>`, resolving dependencies first.
- The build cache is keyed by a content hash of the compiler
  version, the build mode, all project sources, and the store
  copies of the dependencies — the same program is compiled once
  and reused across projects. The cache is capped
  (`ERIS_CACHE_MAX_BYTES`, default 512 MiB) and evicts
  least-recently-used entries automatically after each store;
  `eris cache status | prune | clear` inspects and manages it.

A runnable demonstration lives in `examples/pkg-demo/` (two apps
sharing one `greeter` package); `scripts/verify_pkg.sh` proves
the sharing end to end.
