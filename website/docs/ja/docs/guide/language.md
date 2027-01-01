---
title: 言語仕様・JSX
description: ErisScript の型システム、null 安全、struct、クラス・interface・ジェネリクス、タプルと分割代入、union と switch、async、エラー、C 相互運用、JSX。
---

# 言語仕様・JSX

## 構文の基本

- 構文は JavaScript そのまま。セミコロンは省略可能（ASI 準拠）
- 型注記は TypeScript 形式の `: 型`
- `const` / `let`、テンプレートリテラル、`for` / `for..of` / `for..in`、`switch`、スプレッド、残余引数に対応
- モジュールは `import { x } from "./mod.ers"` / `export` / `export ... from` で構成
- `std:` 指定子（`std:fs` など）で標準ライブラリを import

```ers
export function greet(name: string): string {
  return `Hello, ${name}!`;
}
```

## 型システム

`any` / `unknown` / `undefined` は存在しません。型が推論できない場合は明示的な型注記が必要で、推論失敗はコンパイルエラーになります。

| 型 | 別名（同一型） | 説明 |
| --- | --- | --- |
| `int64` | `int` | 64bit 整数 |
| `float64` | `number` | 64bit 浮動小数 |
| `float32` | `float` | 32bit 浮動小数 |
| `int32` / `uint8` | — | 固定幅整数 |
| `char32` | `char` | Unicode コードポイント |
| `string` | — | 所有権付き UTF-8 文字列 |
| `stringview` | `str` | 借用文字列ビュー |
| `bool` | — | 真偽値 |
| `T[]` | — | 配列 |
| `[T, U]` | — | タプル（値型・固定長） |
| `Map<K, V>` / `Set<T>` | — | 挿入順の連想配列／集合 |
| `T?` | — | nullable（`null` または `T`） |
| `A \| B` | — | 共用型（union） |

型エイリアスは同じ型の別名であり、混在しても変換もエラーも発生しません。

```ers
let a: number = 1.5;
let b: float64 = a;   // 同じ型
let hp: int = 100;
let hp2: int64 = hp;  // 同じ型
```

### null 安全

`null` は `T?` 型で表し、`?.` / `??` / `??=` で安全に扱います。

```ers
interface User { name: string, score: int }
type Point = { x: float, y: float };

let missing: User? = null;
console.log(missing?.name ?? "none");

function findUser(): User? {
  return { name: "Sofia", score: 100 };
}
const found = findUser();
if (found !== null) {
  console.log(found.name); // 絞り込み後は非 nullable
}

let port: int? = null;
port ??= 3000;
port ??= 4000; // 既に値があるので変化しない
```

### 共用型（union）と網羅 switch

タグ付き union はリテラルフィールドで判別し、`switch` の網羅性がコンパイル時に検査されます。有限の判別子（union タグ・`bool`）では `default` なしで漏れがエラーになります。

```ers
type Shape =
  | { kind: "circle", radius: int }
  | { kind: "rect", w: int, h: int };

function area(s: Shape): int {
  switch (s.kind) {
    case "circle": return 3 * s.radius * s.radius;
    case "rect": return s.w * s.h;
  }
  return 0;
}
```

## struct（値型）

`struct` は C レイアウト互換の値型です。インライン格納・コピー意味論を持ち、フィールドとメソッドを定義できます。

```ers
struct Vec3 {
  x: float64;
  y: float64;
  z: float64;

  lengthSquared(): float64 {
    return this.x * this.x + this.y * this.y + this.z * this.z;
  }
}

const v: Vec3 = { x: 1, y: 2, z: 2 };
console.log(v.lengthSquared()); // 9
```

メモリは参照カウントと適応的循環参照回収（GC）で自動管理されます。

## クラス・interface・ジェネリクス

```ers
interface Runner {
  run(): int;
}

class Stack<T> {
  items: T[] = [];

  push(item: T): void { this.items.push(item); }
  pop(): T? { return this.items.pop(); }
  size(): int { return this.items.length; }
}

function identity<T>(x: T): T { return x; }

class Worker implements Runner {
  hits = 0;
  run(): int {
    this.hits++;
    return this.hits;
  }
}
```

- ジェネリクスは単相化（使用された型ごとに実体化）されます
- クラスのフィールドは型推論できます（`helper = new Helper(7)` など）
- `static` フィールド・メソッド、クロージャを保持するフィールドに対応

## タプル型と分割代入

タプルは固定長の値型です。多値返却・分割代入・残余要素・デフォルト値・ネストパターン・`for..of` 分割に対応します。

```ers
function divmod(a: int, b: int): [int, int] {
  return [a / b, a % b];
}

const [q, r] = divmod(17, 5);
console.log(q, r); // 3 2

// 残余要素（タプルは .length を持つ）
const [head, ...tail] = [1, 2, 3, 4];
console.log(head, tail.length); // 1 3

// デフォルト値・nullable 要素
const [da, db = 5] = [1, null];
console.log(da, db); // 1 5

// オブジェクト分割代入（リネーム・ネスト・デフォルト）
const obj = { p: { x: 10, y: 20 }, q: 5 };
const { p: { x, y }, q } = obj;
console.log(x, y, q); // 10 20 5

// 分割代入代入とループ分割
let a = 1;
let b = 2;
[a, b] = [b, a];

const pairs: [string, int][] = [["a", 1], ["b", 2]];
for (const [s, n] of pairs) {
  console.log(s, n);
}
```

## 配列・Map・Set・コールバック

- 配列: `push` / `pop` / `slice` / `reverse` / `fill` / `concat` / `isEmpty` / `at` / `indexOf` / `includes` / `join` / `sort` / `map` / `filter` / `reduce` / `forEach` / `find` / `findIndex` / `some` / `every`
- `Map<K,V>`: `get` / `set` / `has` / `delete` / `clear` / `size` / `forEach` / `for..of`
- `Set<T>`: `add` / `has` / `delete` / `clear` / `size` / `forEach` / `for..of`
- `new Map<K,V>([[...]])`、`new Set<T>([...])`、`new Array<T>(iterable)` で反復可能値から構築可能

コールバックの引数型は要素型から推論されます。

```ers
const nums = [1, 2, 3, 4, 5];
console.log(nums.filter(x => x % 2 === 1).map(x => x * 10));
console.log(nums.reduce((acc, x) => acc + x, 0));
```

詳細は [組み込みグローバル](../api/core.md) を参照してください。

## async / await と並行性

`async` 関数は `Promise<T>` を返し、`await` で完了を待機します。`Promise.all` / `Promise.race` / `Promise.resolve` に対応し、複数コアで並列実行されます。共有変数への一連の操作は `atomic(fn)` で不可分に実行できます。

```ers
async function double(n: int): int {
  return n * 2;
}

const results = await Promise.all([double(1), double(2), double(3)]);
console.log(results);

let counter = 0;
async function bump(): Promise<void> {
  for (let i = 0; i < 1000; i++) {
    counter++;
  }
}
await Promise.all([bump(), bump(), bump()]);
console.log(atomic(() => counter));
```

タスク間通信は `std:channel` の `Channel<T>`、ロックやタスク管理は `std:sync` を利用します。

## エラー処理

`throw` / `try`-`catch` と `T?` のみです。Result 型はありません。`throw` で文字列を投げると自動的に `Error` へラップされます。

```ers
function fail(): void {
  throw new Error("boom");
}

try {
  fail();
} catch (e) {
  console.log(e.message);
  console.log(e.stack);
}
```

## C 相互運用と `unsafe`

C ヘッダを `c:` 指定子で直接 import できます。生ポインタ操作と C 呼び出しは `unsafe {}` ブロック内のみに制限されます。

```ers
import { strlen } from "c:string.h";
import { printf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc"));
  printf("n=%d\n", 42);
}
```

詳しくは [C / Wasm 相互運用](./interop.md) を参照してください。

## JSX（仮想 DOM なし）

JSX は仮想 DOM を作らず、チェーンメソッド呼び出しへ直接展開されます。

```ersx
<Window title="ErisScript" width={960} height={600}>
  <Card padding={18} bg="#162033" radius={12}>
    <Text text="Hello" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="Build" bg="#F43F5E" />
  </Card>
</Window>
```

`std:ui` の `Window` / `Card` / `Text` / `Button` などのコンポーネントを使って UI ツリーを記述し、`renderToString` や `computeLayout` で処理します。外部レンダラ（`eris-wgpu` など）はコアから分離されています。
