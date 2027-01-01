---
title: パッケージ公開
description: 公式レジストリ ErisScript/eris-registry へのパッケージ公開手順とインデックス JSON の形式。
---

# パッケージ公開

パッケージ本体は各作者の GitHub リポジトリ（Release tarball）で管理し、インデックスだけを [ErisScript/eris-registry](https://github.com/ErisScript/eris-registry) へ Pull Request で登録します。詳細なルールはレジストリの `CONTRIBUTING.md` を参照してください。

## 手順

1. パッケージリポジトリに `eris.toml` を含め、バージョンタグ（例: `v1.0.0`）を付けて Release を作成します
2. tarball の SHA-256 を計算します

   ```bash
   curl -sL https://github.com/your-name/my_pkg/archive/refs/tags/v1.0.0.tar.gz | sha256sum
   ```

3. `packages/<first-char>/<name>.json` を追加して Pull Request を送ります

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

GitHub Actions がスキーマ・重複・既存バージョンの不変性・SHA-256・`eris.toml` の存在を自動検証します。

## 公開したパッケージの利用

```bash
eris search my_pkg
eris install my_pkg
```

または `eris.toml` の `[dependencies]` に追加して `eris install -r` / `eris pkg resolve` を実行します。公開されたパッケージは[レジストリページ](../registry.md)にも表示されます。
