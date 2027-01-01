---
title: パッケージと eris.toml
description: eris.toml の書き方、共有ストア、eris.lock、依存関係の解決、キャッシュ、プロジェクトテンプレート。
---

# パッケージと eris.toml

マシン全体で 1 つの Eris ホーム（`$ERIS_HOME`、既定 `~/.eris`）を共有します。依存ソースはプロジェクトごとに複製されず、共有ストア内の 1 コピーを参照します。

```text
~/.eris/store/<name>/<version>/   # 依存ソース（name+version ごとに 1 コピー）
~/.eris/store/registry/           # レジストリから導入したパッケージ
~/.eris/build-cache/              # オブジェクトキャッシュ（ERIS_BUILD_CACHE で変更可）
```

## eris.toml の例

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.4"                   # 任意（互換性通知用）
main = "src/main.ers"          # 省略時は lib.ers / src/lib.ers / main.ers / src/main.ers を探索

[build]
out = "dist/app"
release = true
# target = "wasm32"            # Wasm Component 出力時は "wasm32-wasip2"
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

## 動作の要点

- `import { greet } from "greeter"` は共有ストア内のコピーを参照します
- `eris pkg resolve` で依存をストアへ取得し、`eris.lock` を生成します
- プロジェクトディレクトリで引数なしの `eris build` を実行すると、依存を解決してビルドします
- `eris install -r` は `eris.toml` の依存を一括取得します
- `eris install <pkg>[@ver]` はレジストリから個別に導入します
- `eris install <git-url> [--name <pkg>] [--rev <rev>]` で Git リポジトリから導入できます
- `eris cache status | prune | clear` でキャッシュの確認・整理・削除ができます
- コールドビルド計測時は `ERIS_NO_CACHE=1` を使います

実動デモは `examples/pkg-demo/` にあります。

## プロジェクトテンプレート

```bash
eris new my-cli --template cli
eris new my-lib --template lib
eris new my-wasm --template wasm
eris new my-http --template http
eris new my-ui --template wgpui
eris new my-game --template eriten
```

`eris init` はカレントディレクトリに生成します（`eris.toml` が既にある場合はエラー）。テンプレートはそれぞれ `eris.toml`・`src/`・テスト・README を生成します。

## 関連コマンド

| コマンド | 説明 |
| --- | --- |
| `eris pkg resolve [<dir>]` | 依存関係を解決して共有ストアへ取得し `eris.lock` を生成 |
| `eris cache status` | キャッシュ状態の確認 |
| `eris cache prune` | 古いキャッシュの整理 |
| `eris cache clear` | キャッシュの全削除 |
| `eris install -r [eris.toml]` | `eris.toml` の依存を一括取得 |
| `eris install <pkg>[@ver]` | レジストリから個別インストール |
| `eris search [<query>]` | 公式レジストリを検索 |
| `eris update [@latest \| vX.Y.Z]` | コンパイラ本体の更新 |

パッケージの公開方法は [パッケージ公開](./publishing.md) を参照してください。
