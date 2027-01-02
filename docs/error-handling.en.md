# Error Handling, Generics, and `eris derive` Guidelines

English | [日本語](error-handling.md)

## 1. Choosing an Error Representation (Three Principles)

Core ErisScript error handling uses `T?` and `throw` / `try`-`catch`, while unrecoverable bugs stop with a runtime `panic`. `std:result` is available at API boundaries where failure details need to be passed as values.

| Principle / Pattern | Recommended use | Example |
| --- | --- | --- |
| Absence: `T?` (`?.` / `??` / `??=`) | Absence is part of normal control flow | `canonicalize(path): string?`, map lookup |
| Recoverable failure: `throw` / `try`-`catch` or `std:result` | Failures callers handle; prefer `std:result` when collecting errors or crossing C/Wasm boundaries | File I/O failure, invalid protocol input, batch validation |
| Unrecoverable bug: `panic` | Contract violations and fatal runtime states | Integer overflow, out-of-bounds access, stack overflow |

## 2. Boundary Conventions (incl. C ABI / Wasm)

- Prefer `T?` or `throw new Error(...)` over magic sentinel values (`""`, `-1`)
- **Do not let exceptions (`throw`) cross C ABI or Wasm boundaries.** Convert them to `T?`, `std:result`, or status codes at the boundary
- When type inference cannot determine a type, annotate `: Type` explicitly

## 3. `class` / `struct` / `interface` / `type` and Mutability Rules

| Keyword | Role | Semantics | Behavior under `const` binding |
| --- | --- | --- | --- |
| `class` | Reference type with data and methods | Heap / RC (shared reference) | Reassignment forbidden (`obj.x = 2` allowed) |
| `struct` | POD / C ABI value type (numbers, `bool`, `char32`, `ptr<T>`, `cstr`, other `struct` only) | Copy-by-value | **Direct field writes forbidden** (`p.x = 3` is an error; use `let p: Vec2` to mutate locally) |
| `interface` | Method contracts and structural data shapes (e.g. JSON) | Contract / shape | Follows the implementing type's rules |
| `type` | Type aliases, unions, and function types | Alias | Follows the underlying type's rules |

- Mutating elements through a reference container (e.g. `const arr: Vec2[] = [...]; arr[0].x = 42;`) remains allowed.
- Use `class` rather than `struct` when multiple references need to share mutable state.

## 4. Reducing Boilerplate with `eris derive`

Use `eris derive` to generate repetitive helpers (`Eq`, `Clone`, `Debug`, `Hash`, `Json`, `Default`) for `struct` and data models instead of duplicating hand-written implementations.

## 5. Related

- `docs/compatibility.en.md`: `v1.x` compatibility policy
- `scripts/check_std_api_diff.py`: Public `std:*` API diff checker
