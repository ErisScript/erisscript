---
title: はじめる
description: ErisScript の概要、インストール方法、最小のプログラム、プロジェクト作成、エディタサポート。
---

# はじめる

ErisScript は JavaScript / TypeScript の構文と書き味を保ったまま、VM や JIT を挟まずに LLVM 18 でネイティブバイナリや WebAssembly へ AOT コンパイルする静的型付け言語です。コンパイラ・標準ライブラリ・ランタイムはすべて ErisScript 自身で書かれた完全セルフホスト実装です。

## 特徴

- 構文はほぼ JavaScript のまま（セミコロン省略可・ASI 準拠・JSX 対応）
- `any` / `unknown` / `undefined` を排除した厳密な静的型付け
- LLVM 18 による AOT コンパイル（VM・JIT・JS エンジンなし）
- C ヘッダを直接 `import` 可能（生ポインタ操作は `unsafe {}` 内のみ）
- WebAssembly 出力（`wasm32` / `wasm32-wasip2`）と `.wasm` モジュールの直接インポート
- コンパイラ自身が ErisScript で書かれた完全セルフホスト
- 公式パッケージレジストリ・共有ストア・`eris update` を標準装備

## 向いている人 / 向いていない人

- **向いている人**: TypeScript の型安全性は欲しいが最終成果物としてネイティブバイナリが必要な人 / C・Rust への移行コストを下げつつ JS の書き味を残したい人 / ゲーム・ツール・CLI・埋め込みで予測可能な性能と小さなバイナリが欲しい人
- **向いていない人**: ランタイムの柔軟性を重視する人 / 既存の巨大な JS エコシステム（npm パッケージ）をそのまま使いたい人

## インストール

[GitHub Releases](https://github.com/ErisScript/erisscript/releases/tag/v1.4.3) から All-in-One パッケージを取得できます。既存環境の更新は `eris update @latest` です。

| プラットフォーム | 方法 |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe`（管理者権限不要、`%LOCALAPPDATA%\ErisScript` にインストール） |
| Linux (x64) | アーカイブを展開して `./install.sh` |
| macOS (arm64 / x64) | アーカイブを展開して `./install.sh` |
| Android (Termux) | arm64 / x64 / x86 向けランタイム＋`std` バンドルを配布 |

::: warning
Linux 32bit は恐らくサポート対象外です。
:::

## はじめてのプログラム

```ers
function square(value: int): int {
  return value * value;
}

console.log(square(12)); // 144
```

`struct` は C レイアウト互換の値型です。

```ers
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

実行するには次のようにします。

```bash
eris --version
eris check hello.ers          # 型チェックのみ
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release  # ビルドしてそのまま実行
```

## プロジェクトを作る

`eris new` / `eris init` でテンプレート付きのプロジェクトを生成できます。

```bash
eris new my-app                      # 既定は cli テンプレート
eris new my-lib --template lib
eris new my-wasm --template wasm
eris init --template http            # カレントディレクトリに生成
```

テンプレートは `cli` / `lib` / `wasm` / `http` / `wgpui` / `eriten` です。生成後は `eris build` と `eris test` を実行できます。

## エディタサポート

- **VS Code** (`editors/vscode/`): TextMate シンタックスハイライト + `eris lsp` クライアント
- **Zed** (`editors/zed/`): ErisScript で書かれ Wasm Component にコンパイルされた拡張ロジック + `eris lsp`
- Open VSX / Neovim 向け拡張は [ErisScript/eris-editors](https://github.com/ErisScript/eris-editors) で提供しています。

詳しくは [エディタサポート](./editors.md) を参照してください。

## 次に読む

- [CLI & オプション](./cli.md) — ビルドモード・クロスコンパイル・Wasm Component・環境変数
- [言語仕様・JSX](./language.md) — 型・struct・タプル・分割代入・union・async・JSX
- [パッケージと eris.toml](./packages.md)
- [C / Wasm 相互運用](./interop.md)
- [API リファレンス](../api/index.md) — `std:*`・組み込みグローバル・エコシステム API
- [作例](../examples.md) / [ベンチマーク](../benchmarks.md)
