---
title: "組み込みグローバル"
description: "console、Math、JSON、parseInt/parseFloat、String/Array/Map/Set、Promise、atomic、Error など追加 import なしで使える組み込み API。"
---

# 組み込みグローバル

追加の `import` なしで使える言語組み込みの型・オブジェクト・メソッドです。

<ApiCore version="v1.3.x" />

## 使い方

### JSON の型付きパースと生成

`JSON.parse<T>` は型引数が必須です。interface を定義してパースすると、フィールド型が保証されます。

```ers
interface User {
  name: string;
  score: int;
  tags: string[];
}

const raw = '{"name":"Sofia","score":100,"tags":["eris","llvm"]}';
const user = JSON.parse<User>(raw);
console.log(user.name, user.score, user.tags.length);

const out = JSON.stringify(user);
console.log(out);
```

### Math と数値パース

`Math` の関数はすべて `number`（float64）を返します。`parseInt` / `parseFloat` は数値の前置部分を読み、数値がなければ `null` を返します。

```ers
console.log(Math.floor(3.7), Math.ceil(3.2), Math.round(2.5));
console.log(Math.max(1, 9, 4), Math.sqrt(16), Math.pow(2, 10));
console.log(Math.PI > 3.14);

const n = parseInt("42px") ?? -1;
const f = parseFloat("3.5e2x") ?? 0.0;
console.log(n, f);
```

### 文字列と配列のメソッド

文字列はコードポイント単位の `length` / `at` / `slice` を持ち、配列は `map` / `filter` / `reduce` などのコールバック API を持ちます。

```ers
const text = "  Hello, ErisScript  ";
const trimmed = text.trim();
console.log(trimmed.toUpperCase());          // HELLO, ERISCRIPT
console.log(trimmed.replace("ErisScript", "Eris"));
console.log("a,b,,c".split(",").length);     // 4
console.log("banana".lastIndexOf("na"));     // 4
console.log("42".padStart(5, "0"));          // 00042

const nums = [1, 2, 3, 4, 5];
const doubled = nums.filter(x => x % 2 === 1).map(x => x * 2);
console.log(doubled.join("-"));              // 2-6-10
console.log(nums.reduce((acc, x) => acc + x, 0)); // 15
```

### async / await・atomic・エラー

async 関数は `Promise<T>` を返し、`Promise.all` で並列実行できます。共有変数の check-then-act は `atomic()` で不可分になります。エラーは `throw` / `try`-`catch` で扱います。

```ers
let counter = 0;

async function work(id: int): Promise<int> {
  let sum = 0;
  for (let i = 0; i < 1000; i++) {
    sum += i;
  }
  atomic(() => { counter++; });
  return sum + id;
}

const results = await Promise.all([work(1), work(2), work(3)]);
console.log(results);
console.log(atomic(() => counter));

try {
  throw new Error("boom");
} catch (e) {
  console.log(e.message);
}
```
