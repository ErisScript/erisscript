---
title: "Built-in Globals"
description: "Built-in APIs available without imports: console, Math, JSON, parseInt/parseFloat, String/Array/Map/Set, Promise, atomic, Error."
---

# Built-in Globals

Language built-in types, objects, and methods available without any import.

<ApiCore version="v1.4.x" />

## Usage

### Typed JSON parsing and serialization

`JSON.parse<T>` requires an explicit type argument. Define an interface so the parsed fields are typed.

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

### Math and number parsing

`Math` functions return `number` (float64). `parseInt` / `parseFloat` parse a leading numeric prefix and return `null` when there is none.

```ers
console.log(Math.floor(3.7), Math.ceil(3.2), Math.round(2.5));
console.log(Math.max(1, 9, 4), Math.sqrt(16), Math.pow(2, 10));
console.log(Math.PI > 3.14);

const n = parseInt("42px") ?? -1;
const f = parseFloat("3.5e2x") ?? 0.0;
console.log(n, f);
```

### String and array methods

Strings have code-point-based `length` / `at` / `slice`; arrays have callback APIs such as `map` / `filter` / `reduce`.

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

### async / await, atomic, and errors

Async functions return `Promise<T>` and can run in parallel with `Promise.all`. Use `atomic()` for indivisible check-then-act updates on shared variables. Errors use `throw` / `try`-`catch`.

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
