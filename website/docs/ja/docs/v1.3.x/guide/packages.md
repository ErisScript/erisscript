---
title: パッケージと eris.toml（v1.3.x アーカイブ）
description: ErisScript v1.3.3 の eris.toml、共有ストア、依存解決、キャッシュ（旧公式サイトアーカイブ）。
---

# パッケージと eris.toml（v1.3.x アーカイブ）

::: warning アーカイブ
v1.3.3 時点の内容です。最新は [v1.4.x のパッケージ](../../guide/packages.md) を参照してください。
:::

マシン全体で 1 つの Eris ホーム（`$ERIS_HOME`、既定 `~/.eris`）を共有します。

```text
~/.eris/store/<name>/<version>/   # 依存ソース（name+version ごとに 1 コピー）
~/.eris/build-cache/              # オブジェクトキャッシュ（ERIS_BUILD_CACHE で変更可）
```

## eris.toml の例

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.0"                   # 任意（互換性通知用）
main = "src/main.ers"          # 省略時は lib.ers / src/lib.ers / main.ers / src/main.ers を探索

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

## 動作の要点

- `import { greet } from "greeter"` は共有ストア内のコピーを参照する（プロジェクトごとに依存ソースを複製しない）
- `eris pkg resolve` で依存をストアへ取得し、`eris.lock` を生成する
- プロジェクトディレクトリで引数なしの `eris build` を実行すると、依存を解決してビルドする
- `eris cache status | prune | clear` でキャッシュの確認・整理・削除が可能
- コールドビルド計測時は `ERIS_NO_CACHE=1` を使う

実動デモは `examples/pkg-demo/` にあります。

## 関連コマンド

| コマンド | 説明 |
| --- | --- |
| `eris pkg resolve [<dir>]` | 依存関係を解決して共有ストアへ取得し `eris.lock` を生成 |
| `eris cache status` | キャッシュ状態の確認 |
| `eris cache prune` | 古いキャッシュの整理 |
| `eris cache clear` | キャッシュの全削除 |
| `eris install -r [eris.toml]` | `eris.toml` の依存を一括取得 |
| `eris install <pkg>[@ver]` | レジストリから個別インストール |
| `eris search [query]` | 公式レジストリを検索 |
| `eris update [@latest \| vX.Y.Z]` | コンパイラ本体の更新 |
