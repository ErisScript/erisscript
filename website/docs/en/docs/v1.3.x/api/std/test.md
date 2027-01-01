---
title: "std:test"
description: "Minimal test helpers (cases, assertions, benches, snapshots)"
---

# std:test

<ApiModule id="test" version="v1.3.x" />

## Usage

### Test cases and assertions

`test(name, fn)` runs immediately when declared, and `finish()` returns the failure count. `eris test` discovers and runs test files automatically.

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
