---
title: Language & JSX
description: ErisScript type system, null safety, structs, classes/interfaces/generics, tuples and destructuring, unions and switch, async, errors, C interop, and JSX.
---

# Language & JSX

## Syntax basics

- JavaScript syntax as-is; semicolons are optional (ASI-compliant)
- Type annotations use TypeScript-style `: Type`
- `const` / `let`, template literals, `for` / `for..of` / `for..in`, `switch`, spread, and rest parameters
- Modules use `import { x } from "./mod.ers"`, `export`, and `export ... from`
- `std:` specifiers (`std:fs`, etc.) import the standard library

```ers
export function greet(name: string): string {
  return `Hello, ${name}!`;
}
```

## Type system

There is no `any`, `unknown`, or `undefined`. If a type cannot be inferred, write it explicitly; inference failure is a compile error.

| Type | Alias (same type) | Description |
| --- | --- | --- |
| `int64` | `int` | 64-bit integer |
| `float64` | `number` | 64-bit float |
| `float32` | `float` | 32-bit float |
| `int32` / `uint8` | — | Fixed-width integers |
| `char32` | `char` | Unicode code point |
| `string` | — | Owned UTF-8 string |
| `stringview` | `str` | Borrowed string view |
| `bool` | — | Boolean |
| `T[]` | — | Array |
| `[T, U]` | — | Tuple (value type, fixed length) |
| `Map<K, V>` / `Set<T>` | — | Insertion-ordered map / set |
| `T?` | — | Nullable (`null` or `T`) |
| `A \| B` | — | Union |

Type aliases are alternative names for the same type; mixing them never converts and never errors.

```ers
let a: number = 1.5;
let b: float64 = a;   // same type
let hp: int = 100;
let hp2: int64 = hp;  // same type
```

### Null safety

`null` is represented by `T?` and handled safely with `?.`, `??`, and `??=`.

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
  console.log(found.name); // narrowed to non-nullable
}

let port: int? = null;
port ??= 3000;
port ??= 4000; // already set, unchanged
```

### Unions and exhaustive switch

Tagged unions are discriminated by literal fields, and `switch` exhaustiveness is checked at compile time. For finite discriminants (union tags and `bool`), a missing case without `default` is a compile error.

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

## struct (value types)

`struct` is a C-layout-compatible value type with inline storage and copy semantics. It can have fields and methods.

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

Memory is managed automatically by reference counting plus adaptive cycle collection.

## Classes, interfaces, and generics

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

- Generics are monomorphized per used type combination
- Class fields infer their types (`helper = new Helper(7)`)
- `static` fields/methods and closure-holding fields are supported

## Tuples and destructuring

Tuples are fixed-length value types supporting multi-value returns, destructuring, rest elements, defaults, nested patterns, and `for..of` destructuring.

```ers
function divmod(a: int, b: int): [int, int] {
  return [a / b, a % b];
}

const [q, r] = divmod(17, 5);
console.log(q, r); // 3 2

// Rest elements (tuples have .length)
const [head, ...tail] = [1, 2, 3, 4];
console.log(head, tail.length); // 1 3

// Defaults and nullable elements
const [da, db = 5] = [1, null];
console.log(da, db); // 1 5

// Object destructuring (renaming, nesting, defaults)
const obj = { p: { x: 10, y: 20 }, q: 5 };
const { p: { x, y }, q } = obj;
console.log(x, y, q); // 10 20 5

// Destructuring assignment and loop destructuring
let a = 1;
let b = 2;
[a, b] = [b, a];

const pairs: [string, int][] = [["a", 1], ["b", 2]];
for (const [s, n] of pairs) {
  console.log(s, n);
}
```

## Arrays, Map, Set, and callbacks

- Array: `push` / `pop` / `slice` / `reverse` / `fill` / `concat` / `isEmpty` / `at` / `indexOf` / `includes` / `join` / `sort` / `map` / `filter` / `reduce` / `forEach` / `find` / `findIndex` / `some` / `every`
- `Map<K,V>`: `get` / `set` / `has` / `delete` / `clear` / `size` / `forEach` / `for..of`
- `Set<T>`: `add` / `has` / `delete` / `clear` / `size` / `forEach` / `for..of`
- Build from iterables with `new Map<K,V>([[...]])`, `new Set<T>([...])`, `new Array<T>(iterable)`

Callback parameter types are inferred from the element type.

```ers
const nums = [1, 2, 3, 4, 5];
console.log(nums.filter(x => x % 2 === 1).map(x => x * 10));
console.log(nums.reduce((acc, x) => acc + x, 0));
```

See [Built-in globals](../api/core.md) for the full surface.

## async / await and concurrency

Async functions return `Promise<T>` and `await` suspends until settled. `Promise.all` / `Promise.race` / `Promise.resolve` run across multiple cores. `atomic(fn)` runs a synchronous check-then-act region indivisibly.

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

Use `std:channel` (`Channel<T>`) for task communication and `std:sync` for locks and task groups.

## Error handling

Only `throw` / `try`-`catch` and `T?` exist; there is no Result type. Throwing a string wraps it in an `Error`.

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

## C interop and `unsafe`

C headers are imported directly with the `c:` specifier. Raw pointer operations and C calls are allowed only inside `unsafe {}`.

```ers
import { strlen } from "c:string.h";
import { printf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc"));
  printf("n=%d\n", 42);
}
```

See [C / Wasm interop](./interop.md) for details.

## JSX (zero virtual DOM)

JSX does not build a virtual DOM; it lowers directly to chained method calls.

```ersx
<Window title="ErisScript" width={960} height={600}>
  <Card padding={18} bg="#162033" radius={12}>
    <Text text="Hello" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="Build" bg="#F43F5E" />
  </Card>
</Window>
```

Build UI trees from `std:ui` constructors such as `Window` / `Card` / `Text` / `Button` and process them with `renderToString` or `computeLayout`. Render backends (such as `eris-wgpu`) remain decoupled from core.
