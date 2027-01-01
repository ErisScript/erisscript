---
title: CLI & オプション
description: eris コマンドのサブコマンド一覧、ビルドモード、リンク、クロスコンパイル、Wasm Component、環境変数。
---

# CLI & オプション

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

## サブコマンド

| コマンド | 説明 |
| --- | --- |
| `eris check [<file.ers>]` | モジュール解決と静的型チェック（`--lang <en\|ja>`、`--no-config`） |
| `eris build [<file.ers>] [-o <out>]` | ネイティブ / Wasm へコンパイル。ファイル省略時は `eris.toml` の `main` を使用 |
| `eris run [<file.ers>] [--] [args...]` | ビルドして実行（一時バイナリは自動削除） |
| `eris test [<file-or-dir>] [--filter <substr>] [--bench] [--update-snapshots] [--release]` | テストファイルの自動検出と実行 |
| `eris wit <path> [--world <name>] [-o <out.ers>] [--check]` | WIT の検証と ErisScript バインディング生成 |
| `eris fmt [--write\|-w] [--check] <file.ers ...>` | コード整形 |
| `eris lsp` | LSP 3.17 サーバー（stdio） |
| `eris new <name> [--template <cli\|lib\|wasm\|http\|wgpui\|eriten>]` | 新しいプロジェクトを作成 |
| `eris init [--template <...>]` | カレントディレクトリにプロジェクトを生成 |
| `eris install [-r [eris.toml]] [<pkg>[@ver] \| <git-url> [--name <pkg>] [--rev <rev>]]` | 依存関係の一括取得／レジストリ・Git から導入 |
| `eris search [<query>]` | 公式パッケージレジストリを検索 |
| `eris pkg resolve [<dir>]` | 依存関係を解決して共有ストアへ取得し `eris.lock` を生成 |
| `eris cache <status\|prune\|clear>` | ビルドキャッシュの確認・整理・削除 |
| `eris update [@latest \| vX.Y.Z \| --check \| --force \| --dir <path>]` | コンパイラ本体の更新 |
| `eris --version` | バージョン表示 |

### build の主なフラグ

`--release|--debug`、`-O0..-O3`、`--target <triple>`、`--cpu <name>`、`--wit <path>`、`--world <name>`、`--zed-api-version <ver>`、`--wasm-custom-section <name=hex>`、`--emit-ir`、`--dump-mir`、`--timings`、`--link <lib>`、`-L <dir>`、`-I <dir>`、`--no-config`。

```bash
eris build app.ers --release -o app
eris build app.ers --release --emit-ir -o app.ll
eris run app.ers --release -- arg1 arg2
```

## リンク

### Windows

配布パッケージに以下が同梱されているため、外部の C ツールチェーンや MSVC なしで単体ビルドできます。

- `bin/lld-link.exe`
- `lib/winlibs/eris_win_entry.obj`
- MinGW-w64 インポートライブラリ（`libucrt.a` など）

同梱リンカが見つからない場合は `clang` へフォールバックします。

### Linux / macOS

`cc`（またはツールチェーン内の `ld.lld`）を使用し、`-lm -lpthread -ldl` をリンクします。外部 C ライブラリは次のように指定します。

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## クロスコンパイル

`--target <triple>` を指定すると、対象プラットフォームの SDK・C ランタイムは同梱されないため **オブジェクトファイル** までを出力します。

```bash
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
eris build --target wasm32 app.ers --release -o app.wasm
eris build --target wasm32-wasip2 app.ers --release -o app.wasm
```

### Wasm Component Model（WIT）/ WASI Preview 2

```bash
# WIT ファイルまたはパッケージディレクトリの検証
eris wit path/to/wit --world my-world --check

# ErisScript バインディングと Canonical ABI ヘルパーの生成
eris wit path/to/wit --world my-world -o src/wit_bindings.ers

# Wasm Component のビルド（カスタムセクション埋め込みにも対応）
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world my-world --release -o dist/ext.wasm
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world extension --zed-api-version 0.7.0 --release -o extension.wasm
eris build src/lib.ers --target wasm32-wasip2 --wasm-custom-section my:sec=deadbeef --release -o app.wasm
```

たとえば [Zed 拡張](https://github.com/ErisScript/erisscript/tree/dev/editors/zed) はこの仕組みで `zed:extension` WIT ワールド向けの Wasm Component としてビルドされています。

## テスト

`eris test` はテストファイル（`*_test.ers` / `tests/` 配下など）を検出して実行します。`std:test` のアサーションを利用します。

```bash
eris test
eris test tests/cases/std_datetime.ers --filter parseIso
eris test --bench                  # std:test の bench() を計測
eris test --update-snapshots       # assertSnapshot のゴールデンファイルを更新
```

## 主な環境変数

| 変数 | 説明 |
| --- | --- |
| `ERIS_HOME` | ErisScript ホームディレクトリ（既定 `~/.eris`） |
| `ERIS_STD_DIR` | `std/` ディレクトリの明示指定 |
| `ERIS_BUILD_CACHE` | ビルドキャッシュの保存先 |
| `ERIS_NO_CACHE=1` | ビルドキャッシュを無効化 |
| `ERIS_C_INCLUDE` | `c:` ヘッダインポート時の追加インクルードパス |
| `ERIS_RUNTIME` | リンクするランタイムライブラリを明示指定 |
| `ERIS_WASM_COMPONENT_RUNTIME` | `--target wasm32-wasip2` 用の `liberis_rt_wasm_component.a` を明示指定 |
| `ERIS_TIMINGS=1` | コンパイル各フェーズの時間を表示 |
| `ERIS_VERIFY_IR=1` | LLVM IR 検証を有効化 |
| `ERIS_LANG=ja` | 診断メッセージの言語 |
