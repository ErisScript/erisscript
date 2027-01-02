---
title: "std:test"
description: "Minimal test helpers (cases, assertions, benches, snapshots)"
---

# std:test

<ApiModule id="test" version="v1.5.x" />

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

### Benchmarks and snapshots (v1.4+)

`bench` measures only under `eris test --bench` and is skipped otherwise. `assertSnapshot` compares against `snapshots/<name>.snap` and can be updated with `eris test --update-snapshots`.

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
