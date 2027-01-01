---
title: "std:test"
description: "簡易テストヘルパー（テスト登録・アサーション・ベンチ・スナップショット）"
---

# std:test

<ApiModule id="test" version="v1.3.x" />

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
