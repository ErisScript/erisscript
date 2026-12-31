<div align="center">

<img src="docs/images/erisscript-icon.png" alt="ErisScript" width="112" />

# ErisScript

**JavaScript の書き味を捨てずに、ネイティブの性能と予測可能性を手に入れる。**

静的型付け・AOT コンパイル・完全セルフホスト
JavaScript(Node, Deno, Bun)より高速 (Node資産使用不可)

[English](readme_en.md) | 日本語

</div>

## なぜ ErisScript か

JavaScript / TypeScript の構文と書き味は捨てたくない。  
しかし最終的には、VM や JIT のオーバーヘッドなしでネイティブバイナリが欲しい。

ErisScript はそのための言語です。

- 構文はほぼ JavaScript のまま（セミコロン省略可、ASI 準拠、JSX 対応）
- `any` / `unknown` / `undefined` を排除した厳密な静的型付け
- LLVM 18 による AOT コンパイル（VM・JIT・JS エンジンを挟まない）
- C ヘッダを直接 `import` 可能（生ポインタ操作は `unsafe {}` 内のみ）
- WebAssembly 出力と `.wasm` モジュールの直接インポートに対応
- コンパイラ自身が ErisScript で書かれた完全セルフホスト

**向いている人**

- TypeScript の型安全性は欲しいが、最終成果物としてネイティブバイナリが必要な人
- C / Rust への移行コストを下げたいが、JS の書き味を残したい人
- ゲーム・ツール・CLI・埋め込みなどで、予測可能な性能と小さなバイナリが欲しい人

**向いていない人**

- ランタイムの柔軟性を重視する人
- 既存の巨大な JS エコシステム（npm パッケージ）をそのまま使いたい人

---

## 特徴

| 項目 | 内容 |
| --- | --- |
| 構文 | JavaScript そのまま。型注記は `: 型`。JSX は仮想 DOM なしでチェーンメソッドへ直接展開 |
| 型 | 静的型付け。`any` / `unknown` なし。`number` = `float64`、`int` = `int64` |
| null | `undefined` なし。`null` は `T?` 型と `?.` / `??` で安全に扱う |
| 値型 | `struct` は C レイアウト互換の値型（インライン格納・コピー意味論） |
| メモリ | 参照カウント＋適応的循環参照回収 |
| 並列 | `async` / `await` を複数コアで実行 |
| C 互換 | C ヘッダを直接 `import`。生ポインタと C 呼び出しは `unsafe {}` 内のみ |
| 出力 | ネイティブバイナリ / WebAssembly（`--target wasm32` / `--target wasm32-wasip2` WIT Component） |

標準ライブラリ: `std:fs` `std:path` `std:io` `std:os` `std:process` `std:time` `std:json` `std:test` `std:c` `std:encoding` `std:regex` `std:channel` `std:bytes` `std:crypto` `std:sync` `std:ui` `std:dom` `std:wasm` `std:net` `std:http` `std:sqlite`  
詳細は [std/README_ja.md](std/README_ja.md)。

---

## クイックスタート

```bash
# インストール後
eris --version
eris check hello.ers          # 型チェックのみ
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release  # ビルドしてそのまま実行
```

最小の例:

```ts
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144
```

`struct` の例（C レイアウト互換の値型）:

```ts
struct Vec3 {
  x: float64;
  y: float64;
  z: float64;

  lengthSquared(): float64 {
    return this.x * this.x + this.y * this.y + this.z * this.z;
  }

  add(o: Vec3): Vec3 {
    return { x: this.x + o.x, y: this.y + o.y, z: this.z + o.z };
  }
}

const a: Vec3 = { x: 1, y: 2, z: 3 };
const b: Vec3 = { x: 10, y: 20, z: 30 };
console.log(a.add(b).lengthSquared()); // 1750
```

C 相互運用の例:

```ts
import { strlen, printf } from "c:string.h";
import { printf as cprintf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  cprintf("n=%d s=%s\n", 42, "eris");
}
```

JSX（仮想 DOM なし・チェーンメソッドへ直接展開）:

```ts
<Window title="ErisScript" width={960} height={600}>
  <Card padding={18} bg="#162033" radius={12}>
    <Text text="Hello" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="Build" bg="#F43F5E" />
  </Card>
</Window>
```

---

## インストール

[GitHub Releases](https://github.com/ErisScript/erisscript/releases) から All-in-One パッケージを取得できます。

| プラットフォーム | 方法 |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe`（管理者権限不要、`%LOCALAPPDATA%\ErisScript` にインストール） |
| Linux (x64) | アーカイブを展開して `./install.sh` |
| macOS (arm64 / x64) | アーカイブを展開して `./install.sh` |
| Android (Termux) | arm64 / x64 / x86 向けランタイム＋std バンドルを配布 |

既存環境の更新: `eris update @latest`

Linux (x64) の動作要件: glibc 2.38 以上（Ubuntu 23.10 / 24.04 以降、または同等のディストリビューション）。コンパイラが使う LLVM とその依存ライブラリ（libedit / libtinfo など）はすべてパッケージに同梱されているため、別途インストールは不要です。

---

## CLI 概要

| コマンド | 説明 |
| --- | --- |
| `eris check [<file.ers>]` | モジュール解決と静的型チェック |
| `eris build [<file.ers>] [-o <out>]` | ネイティブ / Wasm へコンパイル |
| `eris run [<file.ers>] [args...]` | ビルドして実行（一時バイナリは自動削除） |
| `eris fmt [--write] <files...>` | コード整形 |
| `eris lsp` | LSP 3.17 サーバー（stdio） |
| `eris wit <path> [--world <name>] [-o <out.ers>] [--check]` | WIT の検証と ErisScript バインディング生成 |
| `eris search [query]` | 公式パッケージレジストリを検索 |
| `eris install ...` | 依存関係の取得 / レジストリからインストール |
| `eris update [@latest \| vX.Y.Z]` | コンパイラ本体の更新 |

主なフラグ: `--release` / `--debug` / `-O0`〜`-O3` / `--target <triple>` / `--wit <path>` / `--world <name>` / `--zed-api-version <ver>` / `--link <lib>` / `-L` / `-I`

詳細は [docs/build-and-packages_ja.md](docs/build-and-packages_ja.md) を参照。

---

## プロジェクト管理

`eris.toml` を置くと依存解決とビルドが自動化されます。

```toml
[package]
name = "app-a"
version = "0.1.0"
main = "src/main.ers"

[build]
out = "dist/app"
release = true

[dependencies]
greeter = { version = "0.1.0", path = "../greeter" }
```

```bash
eris pkg resolve          # 依存を共有ストアへ取得し eris.lock を生成
eris build                # 引数なしで eris.toml を参照してビルド
```

---

## ドキュメント一覧

| ドキュメント | 内容 |
| --- | --- |
| [BENCH_ja.md](BENCH_ja.md) | ベンチマーク結果と計測条件・技術的注記 |
| [std/README_ja.md](std/README_ja.md) | 標準ライブラリ仕様 |
| [docs/build-and-packages_ja.md](docs/build-and-packages_ja.md) | ビルドモード・リンカ・クロスコンパイル・パッケージ管理 |
| [examples/](examples/) | wgpu UI / SDL / Wasm / C 相互運用 / パッケージデモ など |

---

## ベンチマークについて

小さなマイクロベンチマークにおける現時点のコード生成品質を [BENCH_ja.md](BENCH_ja.md) に公開しています。

**注意**: 「あらゆるワークロードで Rust / C を上回る」という主張ではありません。  
特に `fib` の数値は「関数呼び出しが何倍も速い」のではなく、純粋自己再帰の 1 段インライン化と LLVM CSE による漸化式変換の効果です。詳細は BENCH を参照してください。

---

## エディタサポート

- **VS Code** (`editors/vscode/`): TextMate シンタックスハイライト + `eris lsp` クライアント
- **Zed** (`editors/zed/`): 拡張ロジック自体を ErisScript で記述し Wasm にコンパイル

---

## コントリビュータ / Special Thanks

<!-- CONTRIBUTORS:START -->
<p>
  <a href="https://about.last2014.com"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/last2014-ja-dark.svg" /><img src="docs/images/contributors/last2014-ja-light.svg" width="380" alt="Last2014 (@last2014) — 機能追加・改善・バグ修正" /></picture></a>
  <a href="https://github.com/sofia-gros"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/gh-sofia-gros-ja-dark.svg" /><img src="docs/images/contributors/gh-sofia-gros-ja-light.svg" width="380" alt="sofia-gros (@sofia-gros) — ErisScript 開発者・メンテナー" /></picture></a>
</p>
<!-- CONTRIBUTORS:END -->

<sub>GitHub 上のコントリビュータは GitHub Actions で自動更新されます。Misskey / Forgejo など GitHub 外からの貢献は <a href="contributors.json"><code>contributors.json</code></a> に登録して同じカード形式で表示しています。</sub>

---

## ライセンス

- **ソースコード・ドキュメント**: [Apache License, Version 2.0](LICENSE)
- **ErisScript 公式画像アセット**（`docs/images/erisscript-icon.svg`, `docs/images/erisscript-icon.png`, `docs/images/wgpu_ui_demo.png`）: [MIT License](docs/images/LICENSE)（各画像ファイル内のヘッダ／メタデータにも MIT ライセンスを記載しています）
  - ※ `docs/images/contributors/` 配下のコントリビュータ画像（アバター・カード）は対象外であり、それぞれの権利者に帰属します。
