# Error Handling, Generics, and `eris derive` Guidelines

English | [日本語](error-handling.md)

## 1. Choosing an Error Representation

Core ErisScript error handling uses `T?` and `throw` / `try`-`catch`. `std:result` is available at API boundaries where failure details need to be passed as values.

| Pattern | Recommended use | Example |
| --- | --- | --- |
| `T?` (`?.` / `??` / `??=`) | Absence is part of normal control flow | `canonicalize(path): string?`, map lookup |
| `throw` / `try`-`catch` | Failures that should propagate to callers | File I/O failure, invalid protocol input |
| `std:result` | Boundaries that collect or defer errors as values | Batch validation, parser aggregation |

## 2. Boundary Conventions

- Prefer `T?` or `throw new Error(...)` over magic sentinel values (`""`, `-1`)
- When type inference cannot determine a type, annotate `: Type` explicitly

## 3. Reducing Boilerplate with `eris derive`

Use `eris derive` to generate repetitive helpers for `struct` and data models instead of duplicating hand-written implementations.

## 4. Related

- `docs/compatibility.en.md`: `v1.x` compatibility policy
- `scripts/check_std_api_diff.py`: Public `std:*` API diff checker
