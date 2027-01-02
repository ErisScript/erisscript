# ErisScript v1.x Compatibility Policy

English | [日本語](compatibility.md)

## 1. Compatibility Guarantees (`v1.x`)

Within the `v1.x` series, ErisScript maintains backward compatibility for:

- Core language syntax (JS surface syntax, TS-style annotations, `T?` / `?.` / `??` / `??=`, `struct`)
- Public standard library (`std:*`) exported functions, classes, methods, types, and constants
- `eris.toml` / `eris.lock` required schema fields
- Public CLI subcommands (`check`, `build`, `run`, `test`, `fmt`, `lint`, `doc`, `derive`, `pkg`, `install`, `update`, `cache`, `lsp`, `dap`)

Excluded from stability guarantees:

- Internal `selfhost/` compiler modules and MIR / internal IR format
- Debug/internal `ERIS_*` environment variables
- Flags explicitly marked experimental in release notes

## 2. Versioning & Deprecation Process

- **Patch (`v1.x.Y`)**: Bug fixes, performance improvements, security fixes, documentation updates (no breaking changes)
- **Minor (`v1.X.0`)**: Backward-compatible features, new `std:*` modules, deprecation warnings
- **Major (`v2.0.0`)**: Breaking changes (preceded by at least one minor release of deprecation warnings and a migration guide)

## 3. Reproducible Builds (`eris.lock`)

- Registry dependencies pin exact versions and SHA-256 digests in `eris.lock`, verified before extraction
- `scripts/check_ecosystem_versions.py` validates consistency across official packages
- `scripts/check_std_api_diff.py` detects unintended removals of exported `std:*` symbols across git refs

## 4. Upgrade Checklist Template

When upgrading across minor versions (e.g. `v1.x` → `v1.y`):

1. Verify `eris --version` matches the target release
2. Verify `eris pkg resolve` passes `eris.lock` SHA-256 checks
3. Run `eris test`
4. Track any deprecation warnings before the next minor release
