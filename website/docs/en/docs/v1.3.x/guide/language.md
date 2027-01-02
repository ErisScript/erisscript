---
title: Language & JSX (v1.3.x archive)
description: ErisScript v1.3.3 language reference, types, null safety, structs, JSX, and C interop (previous website archive).
---

# Language & JSX (v1.3.x archive)

::: warning Archived
This is the v1.3.3 language reference. Tuples and destructuring, plus `std:datetime` / `std:cli` / `std:log` / `std:trace`, were added in v1.4. See [v1.5.x language reference](../../guide/language.md) for the latest.
:::

## Features

| Area | Details |
| --- | --- |
| Syntax | JavaScript as-is. Type annotations use `: Type`. JSX lowers directly to chained methods without a virtual DOM |
| Types | Statically typed. No `any` / `unknown`. `number` = `float64`, `int` = `int64` |
| `null` | No `undefined`. `null` is handled safely via `T?` and `?.` / `??` |
| Value types | `struct` is a C-layout-compatible value type (inline storage, copy semantics) |
| Memory | Reference counting + adaptive cycle collection |
| Concurrency | `async` / `await` running across multiple cores |
| C interop | Direct `import` of C headers. Raw pointers and C calls only inside `unsafe {}` |
| Output | Native binary / WebAssembly (`--target wasm32`) |

## Type system

- `int64` = `int`, `float64` = `number`, `float32` = `float`, `char32` = `char`, `string`, `stringview` = `str`, `bool`
- `T[]`, `Map<K, V>`, `Set<T>`, `T?`, unions `A | B`, interfaces, `struct`, classes, generics (monomorphized)
- Type aliases are the same type; mixing them never converts and never errors

```ers
interface User { name: string, score: int }
let missing: User? = null;
console.log(missing?.name ?? "none");

let port: int? = null;
port ??= 3000;
```

### String & Array extensions (v1.3.0)

- String: `trimStart` / `trimEnd` / `repeat` / `padStart` / `padEnd` / `lastIndexOf` / `at`
- Array: `at` / `findIndex` / `reverse` / `fill` / `concat` / `isEmpty`
- `string.codePointAt`, `String.fromCodePoint`, `char32.codePoint` / `isAlphabetic` / `isAlphanumeric`

### Unions and exhaustive switch

```ers
type Shape =
  | { kind: "circle", radius: int }
  | { kind: "rect", w: int, h: int };

function describe(s: Shape): string {
  if (s.kind === "circle") {
    return "circle r=" + s.radius.toString();
  }
  return "rect " + s.w.toString() + "x" + s.h.toString();
}
```

## C interop example

```ers
import { strlen } from "c:string.h";
import { printf as cprintf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  cprintf("n=%d s=%s\n", 42, "eris");
}
```

## JSX (no virtual DOM; lowers directly to chained methods)

```ersx
<Window title="ErisScript" width={960} height={600}>
  <Card padding={18} bg="#162033" radius={12}>
    <Text text="Hello" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="Build" bg="#F43F5E" />
  </Card>
</Window>
```

## Standard library

v1.3.3 bundles 21 standard modules (`std:fs`, `std:path`, `std:io`, `std:os`, `std:process`, `std:time`, `std:json`, `std:encoding`, `std:bytes`, `std:crypto`, `std:regex`, `std:channel`, `std:sync`, `std:ui`, `std:dom`, `std:wasm`, `std:net`, `std:http`, `std:sqlite`, `std:c`, `std:test`). See the [API reference](../api/index.md).
