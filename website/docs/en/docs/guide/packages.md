---
title: Packages & eris.toml
description: eris.toml reference, the shared store, eris.lock, dependency resolution, caching, and project templates.
---

# Packages & eris.toml

A single Eris home (`$ERIS_HOME`, default `~/.eris`) is shared across the whole machine. Dependency sources are not duplicated per project; imports reference the single copy in the shared store.

```text
~/.eris/store/<name>/<version>/   # Dependency source (1 copy per name+version)
~/.eris/store/registry/           # Packages installed from the registry
~/.eris/build-cache/              # Object cache (configurable via ERIS_BUILD_CACHE)
```

## Example eris.toml

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.4"                   # Optional (compatibility notices)
main = "src/main.ers"          # Defaults to lib.ers / src/lib.ers / main.ers / src/main.ers

[build]
out = "dist/app"
release = true
# target = "wasm32"            # use "wasm32-wasip2" for Wasm Components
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

## Key behavior

- `import { greet } from "greeter"` references the copy in the shared store
- `eris pkg resolve` fetches dependencies into the store and generates `eris.lock`
- Running `eris build` with no arguments inside a project resolves dependencies and builds
- `eris install -r` batch-installs dependencies from `eris.toml`
- `eris install <pkg>[@ver]` installs an individual package from the registry
- `eris install <git-url> [--name <pkg>] [--rev <rev>]` installs from a Git repository
- `eris cache status | prune | clear` inspects, prunes, or clears the cache
- Use `ERIS_NO_CACHE=1` when measuring cold builds

A working demo lives in `examples/pkg-demo/`.

## Project templates

```bash
eris new my-cli --template cli
eris new my-lib --template lib
eris new my-wasm --template wasm
eris new my-http --template http
eris new my-ui --template wgpui
eris new my-game --template eriten
```

`eris init` scaffolds into the current directory (error if `eris.toml` already exists). Each template generates `eris.toml`, `src/`, tests, and a README.

## Related commands

| Command | Description |
| --- | --- |
| `eris pkg resolve [<dir>]` | Resolve dependencies into the shared store and generate `eris.lock` |
| `eris cache status` | Check cache status |
| `eris cache prune` | Prune old cache entries |
| `eris cache clear` | Delete all cached files |
| `eris install -r [eris.toml]` | Batch-install dependencies from `eris.toml` |
| `eris install <pkg>[@ver]` | Install an individual package from the registry |
| `eris search [<query>]` | Search the official registry |
| `eris update [@latest \| vX.Y.Z]` | Update the compiler itself |

See [Publishing packages](./publishing.md) for how to publish a package.
