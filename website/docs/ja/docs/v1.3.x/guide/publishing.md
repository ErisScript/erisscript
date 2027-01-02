---
title: パッケージ公開（v1.3.x アーカイブ）
description: ErisScript v1.3.3 時点の公式レジストリへのパッケージ公開手順（旧公式サイトアーカイブ）。
---

# パッケージ公開（v1.3.x アーカイブ）

::: warning アーカイブ
v1.3.3 時点の内容です。最新は [v1.5.x のパッケージ公開](../../guide/publishing.md) を参照してください。
:::

パッケージ本体は各作者の GitHub リポジトリ（Release tarball）で管理し、インデックスのみ [ErisScript/eris-registry](https://github.com/ErisScript/eris-registry) へ PR 送信します。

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

GitHub Actions がスキーマ・重複・既存バージョンの不変性・SHA-256・`eris.toml` の存在を自動検証します。

公開したパッケージは `eris search <name>` / `eris install <name>` で利用でき、[レジストリページ](../registry.md)にも表示されます。
