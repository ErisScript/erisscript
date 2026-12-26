# std — the ErisScript standard library

Bundled modules, imported with `std:` specifiers:

```ts
import { readFileSync } from "std:fs";
```

The compiler finds this directory the same way it finds the
runtime library: `$ERIS_STD_DIR`, then `std/` next to the `eris`
executable, then the repository layout relative to the
executable, then `./std`. Module names are bare identifiers
(`std:fs`), never paths.

## Modules

### std:fs — synchronous file system (text-first)

`readFileSync(path): string`, `writeFileSync(path, text)`,
`appendFileSync(path, text)`, `existsSync(path): bool`,
`mkdirSync(path)` (creates parents, succeeds if present),
`readdirSync(path): string[]` (names only, sorted),
`statSync(path): FileStat` (`{ size, mtimeMs, isFile,
isDirectory }`), `removeSync(path)` (files), `removeDirSync(path)`
(empty directories), `copyFileSync(from, to)`,
`renameSync(from, to)`.

Files are UTF-8 text; reading a file that is not valid UTF-8
throws. Every failure throws a catchable `Error` whose message
names the path and the OS error, e.g.
`failed to read file '/x/y.txt': No such file or directory (os error 2)`.

### std:path — POSIX path strings (pure ErisScript)

`separator` (`"/"`), `isAbsolute`, `join(...parts)`, `normalize`,
`basename`, `dirname`, `extname`. POSIX semantics on every
platform in this version: `/` is the separator and `.` / `..`
resolve lexically (no symlink awareness).

### std:io — stdin/stdout basics

`readLineSync(): string?` (next line without its terminator,
`null` at end of input), `readStdinSync(): string`,
`writeStdout(text)`, `writeStderr(text)` (raw text, no newline
added).

### std:os

`platform(): string` (`"linux"` / `"darwin"` / `"win32"`),
`arch(): string` (`"x64"` / `"arm64"`), `homeDir(): string?`,
`tmpDir(): string`, `cpuCount(): int`.

### std:process

`args: string[]` (arguments after the program name —
`eris run app.ers a b` gives `["a", "b"]`), `env(name): string?`,
`envOr(name, fallback)`, `cwd(): string`, `exit(code)`,
`pid(): int`.

### std:time

`now(): int` (Unix epoch milliseconds), `sleep(ms)`,
`parts(ms): TimeParts` and `partsNow()` (UTC calendar fields:
`year, month, day, hour, minute, second, millis, weekday` with
weekday 0 = Sunday), `toIsoString(ms)` (ISO 8601 UTC). UTC only —
no time zones in this version.

### std:json

`isValidJson(text): bool` (never throws), plus the typed wrappers
`parse<T>(text)` / `stringify<T>(value)` — the same operations as
the globals `JSON.parse<T>` / `JSON.stringify`.

### std:test

A tiny test helper usable from any program. `test(name, fn)` runs
immediately and reports failures as they happen;
`assertEqual` (compares with `!==` — value equality for
primitives, identity for objects/arrays), `assertTrue`,
`assertThrows`, and `finish(): int`, which prints a summary and
returns the failure count.

### std:c — C boundary helpers (Phase 9)

`toCString(s): CString` (an owned, NUL-terminated copy of a
string, as a value type with a `ptr: cstr` field and a `free()`
method), `fromCString(p: cstr): string` (copies a C string into
an ErisScript string; never takes ownership), and
`cstrLength(p: cstr): int`. The lifetime rules are at the top of
`std/c.ers`: a `string` passed directly to a C call is converted
scoped to that call, while a `CString` from `toCString` is owned
by its holder and freed exactly once with `.free()`.

### std:encoding — UTF-8 byte codec (Phase 11)

`TextEncoder.encode(text): uint8[]` (the string's UTF-8 bytes;
index the result to read individual bytes) and
`TextDecoder.decode(bytes): string`. Decode always validates:
invalid UTF-8 throws a catchable `Error` naming the first invalid
byte index (the JS `{ fatal: true }` behavior, made
unconditional). UTF-8 only — no labels or options in this
version.

### std:regex

`RegExp` class with `test`, `match` (first match or `null`),
`captures` (`(string?)[]`: whole match first, then groups,
`null` for non-participating groups, empty array for no match),
`replace` (all matches; `$1` / `$name` expansion in the
replacement), `split`; plus the one-shot `testRegex(pattern,
text)`. Backed by the Rust `regex` crate: patterns use Rust regex
syntax (no look-around, no backreferences), there are no flags,
matching is case-sensitive and `.` does not match a newline. An
invalid pattern throws a catchable `Error`.

## Core globals completed in Phase 7

- `Math`: `floor, ceil, round, trunc, abs, sign, sqrt, pow, exp,
  log, log2, log10, sin, cos, tan, asin, acos, atan, atan2, sinh,
  cosh, tanh, cbrt, hypot, max, min, random`, and the constants
  `PI` / `E`. Everything returns `number`, as in JS; `round`,
  `sign`, `max` / `min` keep the JS edge semantics (half rounds
  toward +∞, `Math.max()` arguments fold pairwise so `NaN`
  propagates).
- `JSON.parse<T>(text)` / `JSON.stringify(value)`: typed
  conversion for records, interfaces, arrays, tuples, primitives
  (including `char` as a one-character string), `Map` with string
  keys (integer/char/bool keys are stringified on write), `Set`
  (as a JSON array), nullable values, and discriminated unions
  (stringify only). Class instances cannot be produced by
  `parse` (their constructors are not run) — parse into an
  interface with the same fields. Malformed input and shape
  mismatches throw an `Error` carrying line/column position,
  e.g. `JSON type mismatch at line 1, column 10: expected string,
  found number`, `JSON object at line 1, column 1 is missing
  required field 'qty'`.
- `parseInt(text): int?` / `parseFloat(text): number?`: JS prefix
  parsing (leading whitespace, sign, `0x` hex for `parseInt`,
  `Infinity` for `parseFloat`), `null` when there is no numeric
  prefix. `parseInt` saturates to the `int64` range on overflow
  (JS would return a float approximation).
- `atomic<T>(fn: () => T): T`: runs `fn` as one indivisible unit
  (SPEC §7.2). Single operations on shared (cross-task) variables
  are already indivisible on their own; `atomic` extends that to a
  whole check-then-act sequence: while the callback runs, its
  shared-variable operations cannot interleave with another
  `atomic` region or with a single shared operation from another
  task. The callback must be synchronous (an `async` callback is a
  compile error — it would return before its body ran). Regions
  nest freely (reentrant, never self-deadlocking), the callback's
  return value is the call's value, and a throw inside the
  callback still releases the region as the exception unwinds.

## String / char additions in Phase 11 (gap A-1 / A-3)

- `string.codePointAt(index): int?`: the Unicode code point at a
  code-point index (the index units every string operation here
  uses — not JS's UTF-16 code units); `null` when out of range.
- `String.fromCodePoint(cp): string`: a one-character string for
  a code point (an `int`, or a `char32`). Throws a catchable
  `Error` for an invalid code point (negative, above U+10FFFF,
  or a UTF-16 surrogate — a lone surrogate cannot be represented
  in an always-valid-UTF-8 string, where JS would produce one).
- `char32.codePoint(): int`: the character's code point value
  (the language has no casts; this is the typed bridge, with
  `String.fromCodePoint` as its reverse).
- `char32.isAlphabetic(): bool` / `char32.isAlphanumeric(): bool`:
  exactly Rust's `char::is_alphabetic` / `char::is_alphanumeric`,
  answered from generated Unicode range tables in the runtime
  (`runtime/src/unicode_tables.rs`, generated by
  `runtime/gen_unicode_tables.rs`; the exhaustive differential
  check is `scripts/verify_unicode.sh`). These are the predicates
  identifier lexing uses.

Known deviations in this version:

- JSON object key order in `stringify` output follows the
  runtime Map's deterministic hash order, not insertion order
  (the same order `for-of` over a `Map` yields). Programs must
  not depend on key order; the M2 verifier compares parsed
  values, not text.
- 128-bit integers cross JSON as floats (exact only up to 2^53,
  the same cliff JS has).
- `std:time` decomposes in UTC only.

## The internal native-binding mechanism

Most of std is written in ErisScript (all of std:path, most of
std:time / std:test / std:process). Where a module needs the OS,
its source declares bodyless functions:

```ts
declare function _statRaw(path: string): int[];
```

This is **not** a user-facing feature, and it is fenced off three
ways:

1. The parser accepts `declare function` anywhere, but the
   checker rejects it unless the declaration's merged name starts
   with `std$` — the prefix the CLI module linker assigns to
   bundled std modules (`std$fs$readFileSync`). User code that
   writes `declare function` gets an error.
2. Declarations must be fully annotated, non-generic, without
   rest/default parameters, and use only "native-safe" types
   (scalars, strings, arrays/maps/sets/records of those, nullable
   heap values) — the checker enforces this.
3. Codegen binds each declaration to a runtime symbol through an
   explicit table keyed by (module, declared name) in
   `eris-codegen` (`native_symbol`). A declaration with no table
   entry is a compile error; nothing is guessed from the name.

The runtime side is a set of `eris_std_*` functions in the
runtime crate. They follow the established ownership conventions
(parameters are borrowed heap objects; produced values are owned
+1 references the caller releases), and every failure is raised
as a catchable ErisScript `Error` via `eris_throw` — no Rust
panic crosses into user code.

`JSON.parse` / `JSON.stringify` do not use this mechanism: they
are compiler builtins (like `console.log`) whose conversion code
is generated per target type, walking a runtime DOM
(`eris_json_*` in the runtime crate).
