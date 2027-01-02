---
title: Publishing packages (v1.3.x archive)
description: Publishing packages to the official registry as of ErisScript v1.3.3 (previous website archive).
---

# Publishing packages (v1.3.x archive)

::: warning Archived
This documents v1.3.3. See [v1.5.x publishing](../../guide/publishing.md) for the latest.
:::

Host your package source in your own GitHub Releases and submit metadata via Pull Request to [ErisScript/eris-registry](https://github.com/ErisScript/eris-registry).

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
      "eris": ">=1.3.3"
    }
  }
}
```

GitHub Actions automatically validates schema, duplicates, version immutability, SHA-256 checksums, and `eris.toml` presence.

Published packages are usable with `eris search <name>` / `eris install <name>` and appear on the [registry page](../registry.md).
