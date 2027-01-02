# ビルドとパッケージ管理

[English](build-and-packages.md) | 日本語

## ビルドモード

`eris build` は既定で **debug モード**、`--release` 指定で **release モード** としてコンパイルします。

| 項目 | debug（既定） | release（`--release`） |
| --- | --- | --- |
| 整数／シフトのオーバーフロー | **検出**（実行時にパニック） | **ラップ**（2 の補数） |
| ゼロ除算 | パニック | パニック（両モード共通） |
| `int` 最小値 / -1 | パニック | ラップ |
| シフト量 | 検出（ビット幅以上でパニック） | ビット幅でマスク |
| LLVM 最適化 | `-O0` | `default<O3>` |

`-O0`〜`-O3` は **最適化レベルのみ** を上書きします。整数演算のオーバーフロー挙動は変更しません。  
`--debug` と `--release` が両方指定された場合は、最後の指定が有効になります。

`eris run` も同じフラグを受け付けます。

---

## リンク

### Windows

配布パッケージに以下が同梱されているため、外部の C ツールチェーンや MSVC なしで単体ビルドできます。

- `bin/lld-link.exe`
- `lib/winlibs/eris_win_entry.obj`
- MinGW-w64 インポートライブラリ（`libucrt.a` など）

同梱リンカが見つからない場合は `clang` へフォールバックします。

### Linux / macOS

`cc`（またはツールチェーン内の `ld.lld`）を使用し、`-lm -lpthread -ldl` をリンクします。

Linux (x64) の All-in-One パッケージは、LLVM 本体に加えてその依存ライブラリ（libxml2 / libzstd / libffi / libedit / libtinfo / libbsd / libmd）をすべて同梱します。動作要件は glibc 2.34 以上です（Ubuntu 22.04 / Debian 12 / RHEL 9 以降相当）。リリース CI は Ubuntu 22.04 上でビルドし、依存がパッケージ外へ解決していないか・同梱物の GLIBC 要件がこのフロアを超えていないかを検証したうえで、クリーンな Ubuntu 22.04 / Debian 12 コンテナでスモークテストを行います。

外部 C ライブラリは `--link <lib>` と必要に応じて `-L <dir>` で明示します。

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

---

## クロスコンパイル

`--target <triple>` を指定すると、対象プラットフォームの SDK・C ランタイムが同梱されないため、**オブジェクトファイル** までを出力します。

```bash
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
eris build --target wasm32 app.ers --release -o app.wasm
eris build --target wasm32-wasip2 app.ers --release -o app.wasm
```

### Wasm Component Model (WIT) / WASI Preview 2（`v1.4.0`）

```bash
# WIT ファイルまたはパッケージディレクトリの検証
eris wit path/to/wit --world my-world --check

# ErisScript バインディングと Canonical ABI ヘルパーの生成
eris wit path/to/wit --world my-world -o src/wit_bindings.ers

# Wasm Component のビルド（必要に応じて zed:api-version 等のカスタムセクションを埋め込み）
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world my-world --release -o dist/ext.wasm
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world extension --zed-api-version 0.7.0 --release -o extension.wasm
eris build src/lib.ers --target wasm32-wasip2 --wasm-custom-section my:sec=deadbeef --release -o app.wasm
```

---

## パッケージと共有ストア

マシン全体で 1 つの Eris ホーム（`$ERIS_HOME`、既定 `~/.eris`）を共有します。

```text
~/.eris/store/<name>/<version>/   # 依存ソース（name+version ごとに 1 コピー）
~/.eris/build-cache/              # オブジェクトキャッシュ（ERIS_BUILD_CACHE で変更可）
```

### eris.toml の例

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.0"                   # 任意（互換性通知用）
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

### 動作の要点

- `import { greet } from "greeter"` は共有ストア内のコピーを参照する（プロジェクトごとに依存ソースを複製しない）
- `eris pkg resolve` で依存をストアへ取得し、`eris.lock` を生成する
- プロジェクトディレクトリで引数なしの `eris build` を実行すると、依存を解決してビルドする
- `eris cache status | prune | clear` でキャッシュの確認・整理・削除が可能
- コールドビルド計測時は `ERIS_NO_CACHE=1` を使う

実動デモは `examples/pkg-demo/` にあります。

---

## 主な環境変数

| 変数 | 説明 |
| --- | --- |
| `ERIS_HOME` | ErisScript ホームディレクトリ（既定 `~/.eris`） |
| `ERIS_BUILD_CACHE` | ビルドキャッシュの保存先 |
| `ERIS_NO_CACHE=1` | ビルドキャッシュを無効化 |
| `ERIS_C_INCLUDE` | `c:` ヘッダインポート時の追加インクルードパス |
| `ERIS_RUNTIME` | リンクするランタイムライブラリを明示指定 |
| `ERIS_WASM_COMPONENT_RUNTIME` | `--target wasm32-wasip2` 用の `liberis_rt_wasm_component.a` を明示指定 |
| `ERIS_TIMINGS=1` | コンパイル各フェーズの時間を表示 |
| `ERIS_VERIFY_IR=1` | LLVM IR 検証を有効化 |
| `ERIS_LANG=ja` | 診断メッセージの言語 |

---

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
