<div align="center">

# ErisScript

**JavaScriptの構文のまま、ネイティブへ。**

書き方は JavaScript そのまま、実行は AOT コンパイルされた機械語。VM も JIT も JS エンジンも挟まない、静的型付けのネイティブ言語。

[言語仕様](SPEC.md) · [開発計画](PLAN.md) · [展望](VISION.md) · [コード例](EXAMPLE-DISCORD.md)

</div>

```ts
function square(value: int): int {
  return value * value
}
console.log(square(12))  // 144
```

ErisScript（エリスクリプト、略称 Eris）は、構文と扱い方を JavaScript に統一し、型と内部の振る舞いをネイティブ向けに設計し直した言語です。既存の JS ライブラリとの互換性は持ちません。その代わり、型は全部コンパイル時に確定し、`any` は存在せず、C のライブラリを直接呼べます。

```mermaid
flowchart LR
  ERS[.ers ソース] --> Lex[字句解析]
  Lex --> Parse[構文解析]
  Parse --> Check[型検査]
  Check --> Codegen[LLVM コード生成]
  Codegen --> Machine[ネイティブバイナリ]
  Machine --> CABI[C ABI・OS API]
```

## 設計の要点

| 項目 | ErisScript |
| --- | --- |
| 構文 | JavaScript そのまま（型注記は TS 風の `: 型`）。他言語の記法は持ち込まない |
| 型 | 静的型付け。`any` / `unknown` は無い。型は精密名と JS 名の2つの名前を持つ（`number` ＝ `float64`、`int` ＝ `int64`） |
| 型省略 | 推論で確定する。決めきれなければコンパイルエラー（動的型にはならない） |
| 実行 | AOT で機械語へコンパイルし直接実行。VM・JIT・インタプリタなし。単一バイナリで配布 |
| メモリ管理 | 参照カウント＋循環参照だけ小さな回収機構が自動回収。書く人は何も書かない |
| 並列 | `async` / `await` のまま、ランタイムが複数コアで実行する。競合の守りは変数の仕組みに組み込み |
| エラー | `throw` / `try-catch` と、無い場合の `T?`（nullable）のみ。Result 型は置かない |
| 数値の細部 | JS には合わせない。低レベルの振る舞いは Rust / C を参照（整数除算の切り捨て、桁あふれはデバッグ時検出など） |
| C 互換 | C ヘッダを直接 import。C ABI 双方向。ポインタ等の生操作は `unsafe {}` の中だけ |
| null | `null` のみ（`undefined` は無い）。`?.` / `??` / `??=` は JS の形のまま、`T?` 型にだけ使える |

## 開発状況

設計は確定済み（[SPEC.md](SPEC.md) v0.4）。実装は [PLAN.md](PLAN.md) のフェーズで進めています。

| フェーズ | 内容 | 状態 |
| --- | --- | --- |
| Phase 0 | 土台（ワークスペース、LLVM 連携の実験、テストランナー） | ✅ 完了 |
| Phase 1 | 字句解析 | 次 |
| Phase 2 | 構文解析 | |
| Phase 3 | 型検査 | |
| Phase 4 | コード生成 v0.1（FizzBuzz がネイティブで動く） | |
| Phase 5 | ランタイム基礎（参照カウント、例外） | |
| Phase 6 | 言語機能の拡充 | |
| Phase 7 | std 核 | |
| Phase 8 | async ランタイム（本当の並列） | |
| Phase 9 | C 互換（ヘッダ直接 import） | |
| Phase 10 | 最適化と配布 | |
| Phase 11 | セルフホスト（コンパイラを ErisScript で書き直す） | |
| Phase 12 | 仕上げ | |

コンパイラは最初 Rust で書き（ブートストラップ）、最終的に ErisScript 自身で書き直します。バックエンドは LLVM 18（C API 経由）。

## リポジトリ構成

```
compiler/    初代コンパイラ（Rust、クレート: lexer / parser / checker / codegen / cli）
runtime/     ランタイムライブラリ（生成バイナリへ静的リンク）
std/         標準ライブラリ（SPEC §8）
tests/       言語テスト（.ers と期待出力のペア）
examples/    サンプル
scripts/     開発用スクリプト（スモークテスト等）
```

## 開発環境

- Rust（`cargo`）
- LLVM 18（`/usr/lib/llvm-18`、`compiler/.cargo/config.toml` で固定）

Phase 0 のスモークテスト（LLVM で生成したバイナリが文字を出すところまで）:

```sh
./scripts/smoke_llvm.sh
```

## ドキュメント

- [SPEC.md](SPEC.md) — 言語仕様（決定済み v0.4）
- [PLAN.md](PLAN.md) — 開発手順とフェーズ、完了条件、マイルストーン
- [VISION.md](VISION.md) — 展望（Electron 代替、React 風 UI、wgpu 描画）
- [EXAMPLE-DISCORD.md](EXAMPLE-DISCORD.md) — Discord 風アプリのコード例
