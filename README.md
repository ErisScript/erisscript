<div align="center">

# ErisScript

**JavaScriptの構文のまま、ネイティブへ。**

書き方は JavaScript そのまま、実行は AOT コンパイルされた機械語。VM も JIT も JS エンジンも挟まない、静的型付けのネイティブ言語。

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

## いま使える機能

Phase 6 まで＋エラー詳細化まで実装済みで、以下は全部コンパイルしてネイティブ実行できます。

- **型**: 全整数幅（`int8`〜`int128` / `uint8`〜`uint128`）、`float32/64`、`bool`、`char32`（32ビット文字）、`string` / `str`（ビュー）、タプル、判別 union 型（タグでの絞り込み）
- **class / interface**: フィールド・メソッド・コンストラクタ、`static`、継承と `super`、構造的適合の interface、確定代入検査（未代入フィールドはコンパイルエラー）
- **ジェネリクス**: 関数・クラスの単相化（`Stack<int>` のように使う型ごとに実体化）
- **クロージャ**: 変数を共有キャプチャするアロー関数（内側と外側で同じ値が見える、JS と同じ）
- **配列メソッド**: `map` / `filter` / `reduce` / `forEach` / `find` / `some` / `every` / `sort`（比較関数可）など。コールバックの型は要素型から決まる
- **Map / Set**: 型付きの連想配列と集合、`for-of` で走査可
- **モジュール**: `import` / `export` でファイル分割（循環 import は明示エラー）
- **例外**: `throw` / `try-catch-finally`。例外は発生箇所と呼び出しスタックを持ち、捕まえなければトレース全体を表示
- **エラー表示**: ソース行＋ `^` 下線＋直し方の提示、安定したエラーコード（`E3001` 等）。文面は英語が既定で、`--lang ja` で日本語に切替可
- **メモリ**: 参照カウントで即時解放。大量に作って捨てるループ（20万回）でもピーク RSS 約 8.5 MB で頭打ち

## 実例

FizzBuzz:

```js
for (let i = 1; i <= 100; i++) {
  if (i % 15 === 0) {
    console.log("FizzBuzz");
  } else if (i % 3 === 0) {
    console.log("Fizz");
  } else if (i % 5 === 0) {
    console.log("Buzz");
  } else {
    console.log(i);
  }
}
```

クラス（static、フィールド、コンストラクタ）:

```js
class Xx {
  static aaa: int = 5;
  bbb: string;
  ccc: int = 6;

  constructor() {
    this.bbb = "hello";
    console.log(this.plus());  // 11
  }

  plus(): int {
    return Xx.aaa + this.ccc;
  }
}

const x = new Xx();        // コンストラクタの中で 11 が表示される
console.log(x.bbb);        // hello
```

ジェネリクス（単相化される `Stack<T>`）:

```js
class Stack<T> {
  items: T[] = [];
  push(item: T): void { this.items.push(item); }
  pop(): T? { return this.items.pop(); }
}

const s = new Stack<int>();
s.push(10);
s.push(20);
console.log(s.pop() ?? -1);  // 20
console.log(s.pop() ?? -1);  // 10
console.log(s.pop() ?? -1);  // -1（空なら null なので ?? で既定値）
```

配列のコールバックと例外:

```js
const nums = [1, 2, 3, 4];
const doubled = nums.map(x => x * 2);        // [2, 4, 6, 8]
const total = nums.filter(x => x > 1).reduce((a, b) => a + b, 0);  // 9

try {
  throw new Error("kaboom");
} catch (e) {
  console.log(e.message);  // kaboom
  console.log(e.stack);    // at ... (ファイル:行) の列
}
```

## 使い方

```sh
eris run hello.ers        # コンパイルしてそのまま実行
eris build hello.ers -o hello   # 単一のネイティブバイナリを生成
eris check hello.ers      # 型検査だけ行う
eris check --lang ja hello.ers  # エラーを日本語で表示
```

## 開発状況

設計は確定済み。実装はフェーズ制で進めています。

| フェーズ | 内容 | 状態 |
| --- | --- | --- |
| Phase 0 | 土台（ワークスペース、LLVM 連携の実験、テストランナー） | ✅ 完了 |
| Phase 1 | 字句解析 | ✅ 完了 |
| Phase 2 | 構文解析 | ✅ 完了 |
| Phase 3 | 型検査 | ✅ 完了 |
| Phase 4 | コード生成 v0.1（FizzBuzz がネイティブで動く） | ✅ 完了（M1） |
| Phase 5 | ランタイム基礎（参照カウント、例外） | ✅ 完了 |
| Phase 6 | 言語機能の拡充 | ✅ 完了 |
| Phase 7 | std 核 | ✅ 完了（M2） |
| Phase 7.5 | MIR 導入（Phase 8 の前に追加） | ✅ 完了 |
| Phase 8 | async ランタイム（本当の並列） | ✅ 完了（M3） |
| Phase 9 | C 互換（ヘッダ直接 import） | ✅ 完了（M4） |
| Phase 10 | 最適化と配布 | |
| Phase 11 | セルフホスト（コンパイラを ErisScript で書き直す） | |
| Phase 12 | 仕上げ | |

コンパイラは最初 Rust で書き（ブートストラップ）、最終的に ErisScript 自身で書き直します。バックエンドは LLVM 18（C API 経由）。

## リポジトリ構成

```
compiler/    初代コンパイラ（Rust、クレート: lexer / parser / checker / codegen / cli）
runtime/     ランタイムライブラリ（生成バイナリへ静的リンク）
std/         標準ライブラリ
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

言語仕様のドキュメントは、整い次第ここで公開します。
