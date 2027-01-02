---
title: CLI & オプション（v1.3.x アーカイブ）
description: ErisScript v1.3.3 の CLI サブコマンド、ビルドモード、リンク、クロスコンパイル、環境変数（旧公式サイトアーカイブ）。
---

# CLI & オプション（v1.3.x アーカイブ）

::: warning アーカイブ
v1.3.3 時点の CLI です。`eris wit` / `eris new` / `eris init` や `eris test --bench` / `--update-snapshots` は v1.4 以降で追加されました。最新は [v1.5.x の CLI](../../guide/cli.md) を参照してください。
:::

## ビルドモード

`eris build` は既定で **debug モード**、`--release` 指定で **release モード** としてコンパイルします。

| 項目 | debug（既定） | release（`--release`） |
| --- | --- | --- |
| 整数／シフトのオーバーフロー | **検出**（実行時にパニック） | **ラップ**（2 の補数） |
| ゼロ除算 | パニック | パニック（両モード共通） |
| `int` 最小値 / -1 | パニック | ラップ |
| シフト量 | 検出（ビット幅以上でパニック） | ビット幅でマスク |
| LLVM 最適化 | `-O0` | `default<O3>` |

`-O0`〜`-O3` は最適化レベルのみを上書きし、整数演算のオーバーフロー挙動は変更しません。`--debug` と `--release` が両方指定された場合は最後の指定が有効です。`eris run` も同じフラグを受け付けます。

## CLI サブコマンド

| コマンド | 説明 |
| --- | --- |
| `eris check [<file.ers>]` | モジュール解決と静的型チェック |
| `eris build [<file.ers>] [-o <out>]` | ネイティブ / Wasm へコンパイル |
| `eris run [<file.ers>] [args...]` | ビルドして実行（一時バイナリは自動削除） |
| `eris test [<file-or-dir>] [--filter <substr>] [--release]` | テストファイルの自動検出と実行 |
| `eris fmt [--write\|-w] [--check] <file.ers ...>` | コード整形 |
| `eris lsp` | LSP 3.17 サーバー（stdio） |
| `eris search [<query>]` | 公式パッケージレジストリを検索 |
| `eris install -r [eris.toml] \| <pkg>[@ver] \| <git-url>` | 依存関係の一括取得／レジストリ・Git から導入 |
| `eris pkg resolve [<dir>]` | 依存関係を解決して共有ストアへ取得し `eris.lock` を生成 |
| `eris cache <status\|prune\|clear>` | ビルドキャッシュの確認・整理・削除 |
| `eris update [@latest \| vX.Y.Z]` | コンパイラ本体の更新 |
| `eris --version` | バージョン表示 |

## リンク

- **Windows**: 配布パッケージに `bin/lld-link.exe`・`lib/winlibs/eris_win_entry.obj`・MinGW-w64 インポートライブラリ（`libucrt.a` など）を同梱しているため、外部の C ツールチェーンや MSVC なしで単体ビルドできます（見つからない場合は `clang` へフォールバック）。
- **Linux / macOS**: `cc`（またはツールチェーン内の `ld.lld`）を使用し、`-lm -lpthread -ldl` をリンクします。外部 C ライブラリは `--link <lib>` と必要に応じて `-L <dir>` で指定します。

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## クロスコンパイル

`--target <triple>` を指定すると、対象プラットフォームの SDK・C ランタイムが同梱されないためオブジェクトファイルまでを出力します。

```bash
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
eris build --target wasm32 app.ers --release -o app.wasm
```

## 主な環境変数

| 変数 | 説明 |
| --- | --- |
| `ERIS_HOME` | ErisScript ホームディレクトリ（既定 `~/.eris`） |
| `ERIS_BUILD_CACHE` | ビルドキャッシュの保存先 |
| `ERIS_NO_CACHE=1` | ビルドキャッシュを無効化 |
| `ERIS_C_INCLUDE` | `c:` ヘッダインポート時の追加インクルードパス |
| `ERIS_RUNTIME` | リンクするランタイムライブラリを明示指定 |
| `ERIS_TIMINGS=1` | コンパイル各フェーズの時間を表示 |
| `ERIS_VERIFY_IR=1` | LLVM IR 検証を有効化 |
| `ERIS_LANG=ja` | 診断メッセージの言語 |
