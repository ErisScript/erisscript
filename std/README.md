# `std` — The ErisScript Standard Library

English | [日本語](README_ja.md)

Bundled modules are imported with `std:` specifiers (bare module names, never paths):

```ts
import { readFileSync } from "std:fs";
```

The compiler locates this directory in the following order:
1. `$ERIS_STD_DIR`
2. `std/` next to the `eris` executable
3. Repository layout relative to the executable
4. `./std`

## Module Index

| Module | Summary |
| --- | --- |
| `std:fs` | Synchronous UTF-8 file system operations |
| `std:path` | POSIX path string helpers (pure ErisScript) |
| `std:io` | Standard input/output basics |
| `std:os` | Platform, architecture, home/tmp dirs, CPU count |
| `std:process` | CLI arguments, environment variables, cwd, exit, pid |
| `std:time` | Epoch milliseconds, sleep, UTC calendar parts, ISO 8601 |
| `std:json` | Typed JSON parsing/stringification and validation |
| `std:test` | Minimal in-program test helper |
| `std:datetime` | Time zones (bundled rules), ISO 8601, durations, date arithmetic |
| `std:cli` | Type-safe CLI builder: options, subcommands, help, shell completions |
| `std:log` | Structured logging: levels, text/JSON lines to stderr |
| `std:trace` | Span timing with W3C / OpenTelemetry trace & span ids |
| `std:c` | C string boundary helpers (`CString`, `toCString`, `fromCString`) |
| `std:encoding` | Strict UTF-8 `TextEncoder` / `TextDecoder` |
| `std:regex` | Regular expressions (no flags, no look-around/backreferences) |
| `std:compress` | Pure ErisScript DEFLATE, zlib, gzip, Adler-32, and POSIX ustar tar |
| `std:channel` | Channels for `async` task communication |
| `std:bytes` | Zero-copy `ByteSlice`, growable `ByteBuffer`, Hex/Base64 codecs |
| `std:crypto` | SHA-256, HMAC-SHA256, CRC32, FNV-1a 64, constant-time equal, UUID v4/v7, OS CSPRNG |
| `std:sync` | `Mutex`, `RwLock`, `CancelSource`/`CancelToken`, `TaskGroup` (zero custom syntax) |
| `std:ui` | Decoupled zero-VDOM reactive `Signal` and fluent JSX `UiNode` tree builders |
| `std:wasm` | Sandboxed `.wasm` loader with fuel/memory limits and string marshaling |
| `std:net` | Cross-platform TCP and UDP sockets (POSIX + Win32) |
| `std:http` | Lightweight HTTP/1.1 client and server built on `std:net`, plus an HTTPS client |
| `std:sqlite` | Direct `c:sqlite3.h` SQLite database wrapper (`--link sqlite3`) |
| `std:collections` | `Comparable<T>` interface and generic ordering helpers on bounded type parameters |
| `std:arena` | Bump-allocated `Arena`, `ArenaSlice`, `ArenaMark`, and `withArena` scoped reuse |
| `std:concurrency` | `CancelToken`, `CancelSource`, `TaskGroup`, and timeout deadlines |
| `std:ffi` | Dynamic library loading (`dlopen`/`dlsym`), callback registries, and bitfield helpers |
| `std:iter` | Push-based lazy `Iter<T>` pipelines with early termination |
| `std:math` | `Vec2`/`Vec3`/`Vec4`, `Mat4`, `Quat`, and deterministic `Xoshiro256PlusPlus` PRNG |
| `std:mcp` | JSON-RPC 2.0 / Model Context Protocol (MCP) message and server helpers |
| `std:redis` | RESP2 / RESP3 protocol codec and command builders |
| `std:result` | Result helper utilities for explicit error-value workflows |
| `std:unicode` | Display width (CJK/Hangul/emoji/combining), truncation, padding, and wrapping |
| `std:web` | Lightweight HTTP router, middleware pipeline, and request/response helpers |
| `std:ws` | RFC 6455 WebSocket handshake, framing, masking, and codec helpers |
| `std:dom` | Lightweight HTML/DOM element builder and `toHtml` / `mount` helpers |
| `std:gc` | Incremental cycle GC pacing, pause caps, root limits, and FPS-driven collection |
| `std:simd` | Explicit 128-bit SIMD vector structs (`F32x4`, `F64x2`, `I32x4`) and lane operations |

## Modules

### `std:fs` — Synchronous File System (Text-first)

- `readFileSync(path): string`
- `writeFileSync(path, text)`
- `appendFileSync(path, text)`
- `existsSync(path): bool`
- `mkdirSync(path)` (creates parents; succeeds if already present)
- `readdirSync(path): string[]` (entry names only, sorted)
- `statSync(path): FileStat` (`{ size, mtimeMs, isFile, isDirectory }`)
- `removeSync(path)` (files)
- `removeDirSync(path)` (empty directories)
- `copyFileSync(from, to)`
- `renameSync(from, to)`

Files are UTF-8 text; reading invalid UTF-8 throws. All failures throw a catchable `Error` naming the path and OS error, e.g. `failed to read file '/x/y.txt': No such file or directory (os error 2)`.

### `std:path` — POSIX Path Strings (Pure ErisScript)

`separator` (`"/"`), `isAbsolute`, `join(...parts)`, `normalize`, `basename`, `dirname`, `extname`.

Uses POSIX semantics on every platform in this version: `/` is the separator and `.` / `..` resolve lexically (no symlink awareness).

### `std:io` — Stdin / Stdout Basics

- `readLineSync(): string?` (next line without terminator; `null` at EOF)
- `readStdinSync(): string`
- `writeStdout(text)` / `writeStderr(text)` (raw text, no trailing newline)

### `std:os`

- `platform(): string` (`"linux"` / `"darwin"` / `"win32"`)
- `arch(): string` (`"x64"` / `"arm64"`)
- `homeDir(): string?`
- `tmpDir(): string`
- `cpuCount(): int`

### `std:process`

- `args: string[]` (arguments after the program name — `eris run app.ers a b` gives `["a", "b"]`)
- `env(name): string?` / `envOr(name, fallback)`
- `cwd(): string`
- `exit(code)`
- `pid(): int`

### `std:time`

- `now(): int` (Unix epoch milliseconds)
- `sleep(ms)`
- `parts(ms): TimeParts` / `partsNow()` (UTC calendar fields: `year`, `month`, `day`, `hour`, `minute`, `second`, `millis`, `weekday` where `0` = Sunday)
- `toIsoString(ms)` (ISO 8601 UTC)

UTC only — no time zones in this version.

### `std:json`

- `isValidJson(text): bool` (never throws)
- `parse<T>(text)` / `stringify<T>(value)` — typed wrappers matching the globals `JSON.parse<T>` and `JSON.stringify`

### `std:test`

Minimal test helper usable from any program:
- `test(name, fn)` — runs immediately and reports failures as they happen
- `assertEqual` — compares with `!==` (value equality for primitives, identity for objects/arrays)
- `assertTrue` / `assertThrows`
- `finish(): int` — prints a summary and returns the failure count

### `std:datetime` — Time Zones, ISO 8601, Durations

- Calendar: `isLeapYear`, `daysInMonth`, `weekdayOf`, `dayOfYear`, `addDays`, `addMonths` (day clamped), `daysBetween`, `daysFromCivil`
- Zones: `zone(name)` / `zoneNames()` — bundled IANA names with fixed offsets or rule-based DST (US, EU, and southern-hemisphere AU/NZ rules); `offsetAt(zone, ms)`, `toLocal(zone, ms)`, `fromLocal(zone, ...)` (overlap → first occurrence, gap → standard-time reading)
- ISO 8601 / RFC 3339: `formatIso(ms, zone)`, `parseIso(text)` (offsets `Z` / `±HH:MM` / `±HHMM`, fractional seconds)
- Durations: `parseDurationMs(text)` / `formatDurationMs(ms)` (fixed-length ISO 8601 units; years/calendar months rejected)
### `std:cli` — Command-Line Interface Builder

- `new Cli(prog, description)`, `.option(spec)`, `.command(name, description)` declare the interface once; specs come from `flagOption(...)` / `valueOption(...)` / `optionSpec(...)`
- `parse(args)` — long/short options, `--name=value`, grouped short flags, `--` terminator, defaults and required checks; unknown options/commands throw a user-facing `Error`
- `helpText()` / `commandHelpText(name)` — aligned usage text; `dispatch(args)` routes to handlers registered with `on(name, handler)` / `onRoot(handler)` and handles `--help` / `--version`
- `completions("bash" | "zsh" | "fish" | "powershell")` — completion scripts generated from the same declarations
### `std:log` — Structured Logging

- Levels `TRACE` / `DEBUG` / `INFO` / `WARN` / `ERROR` / `OFF` with `levelName(level)` / `parseLevel(name)`
- `setLevel(level)` / `setLevelByName(name)` — minimum emitted level (default `INFO`); `enabled(level)` reports whether a level would be emitted
- `log(level, msg)` / `logFields(level, msg, fields)` plus `trace` / `debug` / `info` / `warn` / `error` (and `…Fields`) helpers; lines go to stderr
- `setJsonMode(true)` switches emitted lines to JSON; `formatText(level, msg, tsMs, fields)` / `formatJson(...)` render a line for an explicit timestamp without emitting

### `std:trace` — Spans & Trace Context

- `newTraceId()` (32 lowercase hex chars) / `newSpanId()` (16 hex) from the OS CSPRNG — the W3C Trace Context / OpenTelemetry id shapes
- `startSpan(name)` opens a root `Span`; `span.child(name)` continues the same trace; `span.end(): int` returns the duration in ms
- `traceparent(ctx)` renders `00-<traceId>-<spanId>-01`; `parseTraceparent(header)` parses an incoming header into a `SpanContext`, continued with `startSpanWithContext(name, ctx)`

### `std:c` — C Boundary Helpers

- `toCString(s): CString` — returns an owned, NUL-terminated copy (`ptr: cstr` field + `.free()` method)
- `fromCString(p: cstr): string` — copies a NUL-terminated C string into an ErisScript `string` (never takes ownership)
- `cstrLength(p: cstr): int` — byte length of a NUL-terminated C string

**Lifetime rules** (also documented at the top of `std/c.ers`):
- Passing an ErisScript `string` directly to a C call converts it **scoped to that call** — C code must not retain the pointer.
- A `CString` from `toCString()` is owned by its holder and must be freed **exactly once** via `.free()`.

### `std:encoding` — UTF-8 Byte Codec

- `TextEncoder.encode(text): uint8[]` — returns UTF-8 bytes
- `TextDecoder.decode(bytes): string` — always validates UTF-8 (unconditional `{ fatal: true }` behavior); invalid UTF-8 throws a catchable `Error` naming the first invalid byte index

UTF-8 only — no labels or options in this version.

### `std:regex`

- `RegExp` class: `test`, `match` (first match or `null`), `captures` (`(string?)[]`: whole match first, then groups; `null` for non-participating groups, empty array for no match), `replace` (all matches; `$1` / `$name` expansion), `split`
- `testRegex(pattern, text)` — one-shot match

No look-around, no backreferences, no flags; matching is case-sensitive and `.` does not match a newline. Invalid patterns throw a catchable `Error`.

### `std:bytes` — Byte Views & Codecs

- `toU8(v: int): uint8`
- `toHex(bytes): string` / `fromHex(hex): uint8[]`
- `toBase64(bytes): string` / `fromBase64(b64): uint8[]`
- `ByteSlice` — zero-copy view over `uint8[]` (`ByteSlice.from`, `length`, `slice`, `readU16LE`, `readU32BE`, `toUtf8`, etc.)
- `ByteBuffer` — growable fluent builder (`ByteBuffer.create`, `writeU16LE`, `writeU32BE`, `writeUtf8`, `asSlice`, `toBytes`, `hex`)

### `std:crypto` — Hashing, HMAC, UUID & OS CSPRNG

- `sha256(data): uint8[]` / `sha256Hex(text): string` (FIPS 180-4)
- `hmacSha256(key, data): uint8[]` / `hmacSha256Hex(key, data): string` (RFC 2104)
- `crc32(data): int` / `fnv1a64(data): int`
- `constantTimeEqual(a, b): bool` — constant-time byte comparison using a C runtime loop without data-dependent branches; length differences are folded into the result (compare fixed-length secrets or hash variable-length inputs first)
- `uuidv4(): string` — RFC 9562 version 4 random UUID
- `uuidv7(): string` — RFC 9562 version 7 UUID using the current Unix time in milliseconds
- `randomBytes(n): uint8[]` (POSIX `/dev/urandom`, Win32 `BCryptGenRandom`)

### `std:sync` — Structured Concurrency (Zero Custom Syntax)

- `makeChannel<T>(): Channel<T>`
- `Mutex<T>` (`lock`, `unlock`, `get`, `set`, `update`, `withLock`, `close`)
- `RwLock<T>` (`read`, `write`, `close`)
- `CancelSource` / `CancelToken` (`token`, `cancel`, `isCancelled`, `throwIfCancelled`, `close`)
- `TaskGroup<T>` (`add`, `awaitAll`, `token`, `cancel`, `close`)

### `std:ui` — Decoupled Signals & JSX UI Nodes

- `Signal<T>`, `signal<T>(initial)`, `onSignal<T>(s, fn)` — reactive state without virtual DOM
- `UiNode` — fluent builder (`prop`, `id`, `child`, `toDebugString`, `nodeCount`, etc.) usable directly from JSX or chained calls
- Constructors: `Box`, `Row`, `Column`, `Label`, `Button`, `Text`, `Fragment` / `fragment`
- Render backends (such as external `wgpu-native` libraries) remain decoupled outside core

### `std:wasm` — Sandboxed WebAssembly Host

- `WasmInstance.loadFile(path)` / `WasmInstance.loadBytes(bytes)`
- `call(name, args: int[]): int` / `callF64(name, args: float[]): float`
- `memorySize`, `memoryRead`, `memoryWrite`, `writeString`, `readString`, `writeCString`, `readCString`
- Sandbox controls: `setFuel(steps)`, `remainingFuel()`, `setMaxMemoryPages(pages)`, `close()`

### `std:net` — Cross-Platform TCP & UDP Sockets

- `TcpStream` (`connect(host, port, timeoutMs?)`, `setTimeout`, `read`, `readAll`, `readString`, `write`, `writeString`, `close`)
- `TcpListener` (`bind`, `localPort`, `accept`, `close`)
- `UdpSocket` (`bind`, `localPort`, `sendTo`, `recvFrom`, `close`)

Backed by POSIX sockets on Linux/macOS/Android and Winsock2 on Windows (`selfhost/runtime/rt_net.c`).

### `std:http` — Lightweight HTTP/1.1

- `HttpRequest`, `HttpResponse` (`text`, `json`, `notFound`)
- `parseHttpRequest(raw)`, `formatHttpResponse(res)`
- `HttpServer` (`bind`, `localPort`, `serveOnce`, `serve`, `close`)
- `httpRequest(host, port, method, path, body)`, `httpGet(host, port, path)`, `httpPost(host, port, path, body)`
- `HttpBytesResponse`, `httpRequestBytes`, `httpGetBytes`, `httpPostBytes` — binary bodies and extra headers over plain HTTP (`std:net`)
- `httpsRequest(host, port, method, path, body, headers?)`, `httpsGet`, `httpsPost`, `httpsRequestBytes`, `httpsGetBytes` — HTTPS client; TLS is delegated to the system `curl` executable; `headers` is a `Map<string, string>` of `Name: Value` entries
- Header values and request-line components reject CR, LF, NUL and invalid header names; `Host`, `Connection`, `Content-Length` and `Transfer-Encoding` are managed by `std:http` and cannot be supplied via `headers`
- Clients use timeouts (30s connect, 30s idle I/O, 120s total) and response limits (64 MiB body, 1 MiB HTTPS headers); `HttpServer` enforces a 15s idle timeout, 30s request deadline and 64 KiB request cap

### `std:sqlite` — SQLite Bindings (`--link sqlite3`)

- `Database.open(path)` — wraps `c:sqlite3.h` directly via `prepare_v2`/`step`/`finalize`
- `exec(sql)`, `query(sql): SqliteRow[]`, `close()`

### `std:collections` — Comparable & Generic Ordering Helpers

- `Comparable<T>` — `compareTo(other: T): int`, with the derived comparisons (`isLessThan`, `isGreaterThan`, `isLessOrEqual`, `isGreaterOrEqual`) supplied as interface default implementations
- `sort<T extends Comparable<T>>(arr: T[]): T[]` — sorts in place by `compareTo` and returns the array
- `min(a, b)` / `max(a, b)` / `clamp(v, lo, hi)` for any `T extends Comparable<T>`

## Core Globals

- **`Math`**: `floor`, `ceil`, `round`, `trunc`, `abs`, `sign`, `sqrt`, `pow`, `exp`, `log`, `log2`, `log10`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `cbrt`, `hypot`, `max`, `min`, `random`, and constants `PI` / `E`. Returns `number` with JS edge semantics (half rounds toward `+∞`, `NaN` propagates in `max` / `min`).
- **`JSON.parse<T>(text)` / `JSON.stringify(value)`**: typed conversion for records, interfaces, arrays, tuples, primitives (including `char` as a one-character string), `Map` with string keys (integer/char/bool keys stringified on write), `Set` (as a JSON array), nullable values, and discriminated unions (stringify only). Class instances cannot be constructed by `parse` (constructors are not run) — parse into an interface with the same fields. Malformed input and shape mismatches throw an `Error` with line/column info.
- **`parseInt(text): int?` / `parseFloat(text): number?`**: JS prefix parsing (`0x` hex for `parseInt`, `Infinity` for `parseFloat`), returning `null` when no numeric prefix is found. `parseInt` saturates to the `int64` range on overflow.
- **`atomic<T>(fn: () => T): T`**: executes `fn` as one indivisible unit for check-then-act sequences on shared variables across tasks. The callback must be synchronous (an `async` callback is a compile error). Regions are reentrant (never self-deadlocking), and throwing inside still releases the region on unwind.

## String & `char32` Helpers

- `string.codePointAt(index): int?` — Unicode code point at a **code-point index** (not UTF-16 code units); `null` when out of range
- `String.fromCodePoint(cp): string` — one-character string from `int` or `char32`; throws on negative, `> U+10FFFF`, or UTF-16 surrogates
- `char32.codePoint(): int` — typed bridge from `char32` to `int`
- `char32.isAlphabetic(): bool` / `char32.isAlphanumeric(): bool` — Unicode range table predicates used by identifier lexing (`selfhost/runtime/rt_abi.c`)
- **String prototype extensions (v1.3.0)**: `trimStart()`, `trimEnd()`, `repeat(n)`, `padStart(len, pad?)`, `padEnd(len, pad?)`, `lastIndexOf(s)`, `at(index)`
- **Array prototype extensions (v1.3.0)**: `at(index)`, `findIndex(fn)`, `reverse()`, `fill(val, start?, end?)`, `concat(other)`, `isEmpty()`

## Known Deviations

- `JSON.stringify` emits object keys in deterministic hash order rather than insertion order (matching `for-of` over `Map`). Do not rely on key order.
- 128-bit integers cross JSON as floats (exact only up to `2^53`).
- `std:time` decomposes timestamps in UTC only.

## Internal Native-Binding Mechanism

Most of `std` is written in ErisScript (`std:path`, most of `std:time` / `std:test` / `std:process`). Where a module needs OS access, it declares bodyless functions:

```ts
declare function _statRaw(path: string): int[];
```

This is **not** a user-facing feature and is gated in three ways:
1. The checker rejects `declare function` unless its merged name starts with `std$` (the prefix assigned by the CLI module linker to bundled `std` modules).
2. Declarations must be fully annotated, non-generic, without rest/default parameters, and use only native-safe types.
3. Codegen binds each declaration via an explicit `(module, declared name)` table (`native_symbol`); missing entries are compile errors.

On the runtime side, `eris_std_*` functions follow the standard ownership rules (borrowed heap parameters, owned `+1` return values released by the caller) and report errors via `eris_throw`.

`JSON.parse` / `JSON.stringify` do not use this mechanism; they are compiler builtins (like `console.log`) generated per target type over the runtime DOM (`eris_json_*`).
