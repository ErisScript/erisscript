---
title: Publishing packages
description: How to publish a package to the official ErisScript/eris-registry and the index JSON format.
---

# Publishing packages

Host your package source in your own GitHub Releases and submit metadata via Pull Request to [ErisScript/eris-registry](https://github.com/ErisScript/eris-registry). See the registry's `CONTRIBUTING.md` for the full rules.

## Steps

1. Include an `eris.toml` in your package repository and create a release with a version tag (e.g. `v1.0.0`)
2. Compute the tarball SHA-256

   ```bash
   curl -sL https://github.com/your-name/my_pkg/archive/refs/tags/v1.0.0.tar.gz | sha256sum
   ```

3. Add `packages/<first-char>/<name>.json` and open a Pull Request

```json
// packages/<first-char>/<name>.json
{
  "name": "my_pkg",
  "description": "Fast utility library for ErisScript",
  "repository": "https://github.com/your-name/my_pkg",
  "license": "MIT",
  "authors": ["Your Name"],
  "keywords": ["utility"],
  "latest": "1.0.0",
  "versions": {
    "1.0.0": {
      "tag": "v1.0.0",
      "tarball": "https://github.com/your-name/my_pkg/archive/refs/tags/v1.0.0.tar.gz",
      "sha256": "<64-char lowercase hex>",
      "eris": ">=1.4.0"
    }
  }
}
```

GitHub Actions automatically validates the schema, duplicates, version immutability, SHA-256 checksums, and the presence of `eris.toml`.

## Using a published package

```bash
eris search my_pkg
eris install my_pkg
```

Or add it to `[dependencies]` in `eris.toml` and run `eris install -r` / `eris pkg resolve`. Published packages also appear on the [registry page](../registry.md).
