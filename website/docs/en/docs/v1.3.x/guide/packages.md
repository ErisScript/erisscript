---
title: Packages & eris.toml (v1.3.x archive)
description: ErisScript v1.3.3 eris.toml, shared store, dependency resolution, and caching (previous website archive).
---

# Packages & eris.toml (v1.3.x archive)

::: warning Archived
This documents v1.3.3. See [v1.5.x packages](../../guide/packages.md) for the latest.
:::

A single Eris home (`$ERIS_HOME`, default `~/.eris`) is shared across the whole machine.

```text
~/.eris/store/<name>/<version>/   # Dependency source (1 copy per name+version)
~/.eris/build-cache/              # Object cache (configurable via ERIS_BUILD_CACHE)
```

## Example eris.toml

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.0"                   # Optional (compatibility notices)
main = "src/main.ers"          # Defaults to lib.ers / src/lib.ers / main.ers / src/main.ers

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
widget  = { version = "1.2.0", git = "https://example.com/widget.git", rev = "v1.2.0" }
```

## Key behavior

- `import { greet } from "greeter"` references the copy in the shared store (dependency source is not duplicated per project)
- `eris pkg resolve` fetches dependencies into the store and generates `eris.lock`
- Running `eris build` with no arguments inside a project resolves dependencies and builds
- `eris cache status | prune | clear` inspects, prunes, or clears the cache
- Use `ERIS_NO_CACHE=1` when measuring cold builds

A working demo lives in `examples/pkg-demo/`.

## Related commands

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
