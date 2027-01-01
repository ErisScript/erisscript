---
title: "std:test"
description: "簡易テストヘルパー（テスト登録・アサーション・ベンチ・スナップショット）"
---

# std:test

<ApiModule id="test" version="v1.4.x" />

## 使い方

### テストケースとアサーション

`test(name, fn)` は定義したその場で実行され、`finish()` が失敗件数を返します。`eris test` はテストファイルを自動検出して実行します。

```ers
import { assertApprox, assertContains, assertEqual, assertThrows, assertTrue, finish, test } from "std:test";

test("addition", () => {
  assertEqual(1 + 1, 2);
  assertTrue(2 * 3 === 6);
});

test("strings", () => {
  assertContains("hello eris", "eris");
  assertApprox(0.1 + 0.2, 0.3, 1e-9);
});

test("errors", () => {
  assertThrows(() => {
    throw new Error("boom");
  });
});

const failures = finish();
console.log("failures:", failures);
```

### ベンチマークとスナップショット（v1.4+）

`bench` は `eris test --bench` のときだけ計測し、それ以外ではスキップします。`assertSnapshot` は `snapshots/<name>.snap` と比較し、`eris test --update-snapshots` で更新できます。

```ers
import { assertSnapshot, bench, finish, test } from "std:test";

let sink = 0;

test("sum", () => {
  let total = 0;
  for (let i = 0; i < 100; i++) {
    total += i;
  }
  assertSnapshot("sum-0-99", total.toString());
});

const result = bench("sum 1000", () => {
  let total = 0;
  for (let i = 0; i < 1000; i++) {
    total += i;
  }
  sink = total;
});
console.log(result.name, result.iterations, result.nsPerOp);
console.log("sink:", sink);
finish();
```
