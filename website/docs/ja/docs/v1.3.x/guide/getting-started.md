---
title: はじめる（v1.3.x アーカイブ）
description: ErisScript v1.3.3 のクイックスタート、インストール、最小の例、エディタサポート（旧公式サイトアーカイブ）。
---

# はじめる（v1.3.x アーカイブ）

::: warning アーカイブ
このページは v1.3.x（v1.3.3）のアーカイブです。最新の情報は [v1.4.x のドキュメント](../../guide/getting-started.md) を参照してください。
:::

JavaScript / TypeScript の構文と書き味を捨てずに、VM や JIT のオーバーヘッドなしでネイティブバイナリや WebAssembly を得るための言語です。JavaScript（Node / Deno / Bun）より高速に動作します（Node 資産 / npm は使用不可）。

## なぜ ErisScript か

- 構文はほぼ JavaScript のまま（セミコロン省略可、ASI 準拠、JSX 対応）
- `any` / `unknown` / `undefined` を排除した厳密な静的型付け
- LLVM 18 による AOT コンパイル（VM・JIT・JS エンジンを挟まない）
- C ヘッダを直接 `import` 可能（生ポインタ操作は `unsafe {}` 内のみ）
- WebAssembly 出力と `.wasm` モジュールの直接インポートに対応
- コンパイラ自身が ErisScript で書かれた完全セルフホスト

## 向いている人 / 向いていない人

- **向いている人**: TypeScript の型安全性は欲しいが最終成果物としてネイティブバイナリが必要な人 / C・Rust への移行コストを下げつつ JS の書き味を残したい人 / ゲーム・ツール・CLI・埋め込みで予測可能な性能と小さなバイナリが欲しい人
- **向いていない人**: ランタイムの柔軟性を重視する人 / 既存の巨大な JS エコシステム（npm パッケージ）をそのまま使いたい人

## インストール

[GitHub Releases (v1.3.3)](https://github.com/ErisScript/erisscript/releases/tag/v1.3.3) から All-in-One パッケージを取得できます。既存環境の更新: `eris update @latest`

| プラットフォーム | 方法 |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe`（管理者権限不要、`%LOCALAPPDATA%\ErisScript` にインストール） |
| Linux (x64) | アーカイブを展開して `./install.sh` |
| macOS (arm64 / x64) | アーカイブを展開して `./install.sh` |
| Android (Termux) | arm64 / x64 / x86 向けランタイム＋`std` バンドルを配布 |

## 最小の例 & struct の例

```ers
// 最小の例
function square(value: int): int {
  return value * value;
}
console.log(square(12)); // 144

// struct（C レイアウト互換の値型）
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

```bash
eris --version
eris check hello.ers          # 型チェックのみ
eris build hello.ers --release -o hello
./hello
eris run hello.ers --release  # ビルドしてそのまま実行
```

## エディタサポート

- **VS Code** (`editors/vscode/`): TextMate シンタックスハイライト + `eris lsp` クライアント
- **Zed** (`editors/zed/`): Tree-sitter シンタックスハイライト / `eris lsp` 連携
- Open VSX / Neovim 向け拡張も [ErisScript/eris-editors](https://github.com/ErisScript/eris-editors) にて提供しています。

## 次に読む

- [CLI & オプション](./cli.md)
- [言語仕様・JSX](./language.md)
- [パッケージと eris.toml](./packages.md)
- [C / Wasm 相互運用](./interop.md)
- [API リファレンス](../api/index.md) — 21 標準モジュール
- [作例](../examples.md) / [ベンチマーク](../benchmarks.md)
