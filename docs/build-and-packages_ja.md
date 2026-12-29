# ビルドとパッケージ管理

[English](build-and-packages.md) | 日本語

## ビルドモード

`eris build` は既定で **debug モード**、`--release` 指定で **release モード** としてコンパイルします。

| 項目 | debug（既定） | release（`--release`） |
| --- | --- | --- |
| 整数／シフトのオーバーフロー | **検出** — 実行時にパニック | **ラップ**（2 の補数） |
| ゼロ除算 | パニック | パニック（両モード共通） |
| `int` 最小値 / -1 | パニック | ラップ（`/` は最小値、`%` は 0） |
| シフト量 | 検出（ビット幅以上でパニック） | ビット幅でマスク |
| LLVM 最適化 | `-O0` パイプライン | `default<O3>` パイプライン |

`-O0`〜`-O3` は **最適化レベルのみ** を上書きし、整数演算のオーバーフロー挙動は変更しません。`--debug` は debug モードを明示します（`--release` / `--debug` のうち最後の指定が有効）。`eris run` も同じフラグを受け付けます。

## リンク

### Windows（セルフホスト CLI）

Windows 配布パッケージには `bin/lld-link.exe`・`lib/winlibs/eris_win_entry.obj`・MinGW-w64 インポートライブラリ（`libucrt.a`、`libkernel32.a`、`libuser32.a`、`libadvapi32.a`、`libshell32.a`、`libws2_32.a`、`libbcrypt.a`）が同梱されているため、外部の C ツールチェーンや MSVC なしで単体ビルドできます。同梱リンカが見つからない場合は `clang` へフォールバックします。

### Linux / macOS

Unix 系環境では `cc`（またはツールチェーン内の `ld.lld`）を使用し、`-lm -lpthread -ldl` をリンクします。

`c:` ヘッダ経由でインポートした外部 C ライブラリは `--link <lib>`（および必要に応じて `-L <dir>`）で明示的にリンクします。

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## クロスコンパイル

別プラットフォームの `--target <triple>` を指定すると、リンクに必要な対象プラットフォームの SDK・C ランタイムが同梱されないため、**オブジェクトファイル** までを出力します。

```sh
eris build --target x86_64-pc-windows-msvc app.ers -o app.obj   # COFF
eris build --target aarch64-apple-darwin   app.ers -o app.o     # Mach-O
eris build --target aarch64-unknown-linux-gnu app.ers -o app.o  # ELF
```

## パッケージと共有ストア

マシン全体で 1 つの Eris ホーム（`$ERIS_HOME`、既定 `~/.eris`）を共有します。

```text
~/.eris/store/<name>/<version>/   依存ソース（name+version ごとに 1 コピー）
~/.eris/build-cache/              オブジェクトキャッシュ（ERIS_BUILD_CACHE で変更可）
```

プロジェクトディレクトリに `eris.toml` を配置します。

```toml
[package]
name = "app-a"
version = "0.1.0"
eris = "1.0"                   # 任意（互換性通知用）
main = "src/main.ers"          # 任意（省略時は lib.ers / src/lib.ers / main.ers / src/main.ers を探索）

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
widget  = { version = "1.2.0", git = "https://example.com/widget.git", rev = "v1.2.0" }
```

- `import { greet } from "greeter"` は共有ストア内のコピーを参照し、各プロジェクトに依存ソースを重複配置しません。
- `eris pkg resolve` は依存関係をストアへ取得（`path` 依存は変更時のみ更新、`git` 依存は 1 回クローン）し、`eris.lock` を書き出します。
- プロジェクトディレクトリ内で引数なしの `eris build` を実行すると、依存関係を解決して `<project>/<package name>` へビルドします。
- `eris cache status | prune | clear` でキャッシュの状態確認・整理・削除ができます（上限は `ERIS_CACHE_MAX_MB` / `ERIS_CACHE_MAX_BYTES`）。
- コールドビルド時間を測る場合などは `ERIS_NO_CACHE=1` でビルドキャッシュを無効化できます。

実動デモは `examples/pkg-demo/`（2 つのアプリが 1 つの `greeter` パッケージを共有）にあり、`scripts/verify_pkg.sh` でエンドツーエンド検証できます。
