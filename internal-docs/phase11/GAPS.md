# Phase 11 Step 1 — Gap list for the self-host port

Classification: **(a)** language/compiler gap to fill before the affected
stage, **(b)** std gap to fill before the affected stage, **(c)**
port-around — rewrite that part in an ErisScript shape, no new capability
needed. Counts: **(a) 6, (b) 4, (c) 12.** Every item cites the Rust source
that needs it and the ErisScript state that decides the class.

---

## (a) Language / compiler gaps — fill first

### A-1.

**現況（2026-12-27）**: ✅ 解消（Phase 11 Stage 0、2026-12-26）: codePointAt / String.fromCodePoint / char32.codePoint / std:encoding Byte-level access to strings (bytes out, bytes in, code points)
The lexer works on raw bytes (`eris-lexer/src/lib.rs:177` `src: &'a [u8]`,
`:192` `as_bytes()`), the pkg hasher feeds `rel.as_bytes()` and file
bytes into a byte hasher (`eris-cli/src/pkg.rs:96-148, 580-595`), cheader
reads spellings as bytes, and codegen materializes string constants.
ErisScript today offers `charAt` (returns a 1-char `string`;
`eris-checker/src/lib.rs:6605`) and char iteration, but **no** way to get
a string's UTF-8 bytes as `uint8[]`, read a byte at an index, build a
`string` from `uint8[]`, or get a character's code point value
(`codePointAt`/`fromCodePoint` have zero hits in checker and std).
Needed by: lexer, parser (literal decoding), cheader, pkg, codegen
(constants). Small, surgical addition: `string` → bytes view/copy,
bytes → string (validating), `char32` ↔ int conversions.

### A-2.

**現況（2026-12-27）**: 未解消（Stage 6 cheader 移植の前提。その時点で扱う） A C function-pointer to an ErisScript function (C callbacks)
`eris-cheader` drives libclang's `clang_visitChildren` with an
`extern "C" fn collect` callback + `CXClientData` (`eris-cheader/src/lib.rs:111-133`).
Phase 9 C interop treats function pointers as opaque `ptr<void>` and can
*call* function pointers, and `eris build --shared` exposes exported
functions to C — but there is no established way to take the address of
an ErisScript function and hand it to C as a callback together with a
user-data pointer. Needed by: cheader stage only. (Everything else in
the system is callback-free across the C boundary: LLVM's C API as used
here is plain calls, and the runtime exports are called, never
registered.)

### A-3.

**現況（2026-12-27）**: ✅ 解消（Stage 0）: char32.isAlphabetic/isAlphanumeric、全コードポイント差分一致 Unicode character classification for the lexer
Identifier start/continue in the Rust lexer are full-Unicode
`char::is_alphabetic` / `is_alphanumeric` (`eris-lexer/src/lib.rs:667,671`);
the rest of the lexer is ASCII byte tests. ErisScript has no character
classification API at all (no hits in checker or std). The ported lexer
must classify exactly the same code points or identifier acceptance
changes. Fill options: add `char32` classification (alphabetic /
alphanumeric / whitespace) to the core, backed by a Unicode range
table, or embed the range table in the ported lexer itself. Needed
by: lexer stage only; small but must be exact (the differential
corpus includes non-ASCII identifiers).

### A-4.

**現況（2026-12-27）**: ✅ 解消（Stage 0）: 有限判別式の switch 網羅性チェック E3018 Union/match exhaustiveness is not a compile-time guarantee
The Rust sources lean on exhaustive `match` over 49 enums — the biggest
being `TokenKind` (101 variants), `MirOp` (86), `Type` (36), `ExprKind`
(20). ErisScript has discriminated unions and discriminant narrowing,
but a `switch`/if-chain over a union that forgets a member is a runtime
fall-through, not a compile error (no exhaustiveness check exists in
the checker today). During the port this turns a class of Rust compile
errors into silent miscompilations of the compiler itself. Fill:
exhaustiveness checking for switches over discriminated unions (or at
minimum over a designated "enum-like" union), before the parser stage
(the first stage with wide matches). Until filled, the port discipline
is a mandatory throwing `default` arm — that fallback is (c), the check
itself is the (a).

### A-5.

**現況（2026-12-27）**: 未解消（Stage 10 ランタイム書き直しの前提） Raw threads / mutex / condvar / atomics surface for the runtime rewrite
The runtime's scheduler and locks are built on `std::thread::spawn`,
`Mutex`, `Condvar`, `OnceLock`, and `AtomicU64::from_ptr` over object
headers (`runtime/src/lib.rs:114-119, 336, 4606-4639`). ErisScript's
async tasks are the *product* of this machinery, not a way to build it:
the runtime rewrite needs the pthread-level surface through C interop
(`pthread_create`, `pthread_mutex_*`, `pthread_cond_*`) plus atomic
operations on raw memory from `unsafe`. Pointers and `unsafe` exist
(Phase 9); what is missing is a vetted `std:c` (or runtime-internal)
binding set for pthreads and a decision on how atomics are expressed
(LLVM atomicrmw via a small set of intrinsic-like builtins vs. C
helper functions). Needed by: step 4 (runtime rewrite) only — it does
not block any compiler stage.

### A-6.

**現況（2026-12-27）**: 未解消（Stage 10 の前提。PCRE2 バインドか自作かは未決定） A regex engine for the runtime rewrite
`std:regex` is implemented in the runtime with the Rust `regex` crate
(`runtime/Cargo.toml`; `std/regex.ers` documents the semantics:
Rust-regex syntax, no look-around/backreferences). When Rust is
eliminated, the engine must come from somewhere: POSIX `regcomp/regexec`
via C interop has different syntax and semantics (no non-greedy
operators, different classes), so it is not a drop-in. Options are a
binding to a C regex library with compatible syntax (e.g. PCRE2) or an
ErisScript-written engine — either is real work, and the choice changes
user-visible regex semantics if made carelessly. Needed by: step 4
only. Flagged now because it is the largest single unknown in the
runtime rewrite.

## (b) std gaps — fill first

### B-1.

**現況（2026-12-27）**: ✅ 解消（Stage 0）: `std:process` に `spawnSync` / `runSync` / `SpawnResult` を追加（`eris_std_process_spawn_sync`） Child-process execution in `std:process`
The CLI shells out in five places: runtime auto-build via `cargo`
(`eris-cli/src/main.rs:1436`), linker `--version` probe with captured
output (`:1542`), the actual link via `ld.lld`/`cc` with status check
(`:1587-1657`), executing the built binary for `eris run` (`:1941`),
and `git clone` for pkg deps (`eris-cli/src/pkg.rs:335-341`).
`std:process` today is only `args/env/envOr/cwd/exit/pid`
(`std/process.ers`) and the runtime has **no spawn binding at all**.
SPEC §8.2 already promises 子プロセス起動・パイプ・終了待ち・シグナル —
this is implementing a spec'd module, not new design. Needed: spawn
with argv array, optional env/cwd, wait → exit code, and captured
stdout/stderr (for probes). Blocks: CLI stage.

### B-2.

**現況（2026-12-27）**: ✅ 解消（Stage 0）: `std:fs` に `readFileBytes` / `writeFileBytes` を追加（`eris_std_fs_read_bytes` / `eris_std_fs_write_bytes`） Binary file IO in `std:fs`
`std:fs` is text-first: `readFileSync` returns a UTF-8 `string` and
throws on non-UTF-8 content (`std/fs.ers` header). The pkg tool hashes
raw file bytes (`eris-cli/src/pkg.rs:136`) and copies built binaries
around the cache; the CLI must at minimum read arbitrary files
byte-exactly for hashing and future-proofing (headers and sources are
text, but the hasher's contract is bytes). Needed: `readFileBytes ->
uint8[]`, `writeFileBytes`, and stat fields (size, mtime) as numbers —
`_statRaw` already returns an `int[]` internally (`std/fs.ers`), so
this is mostly exposing a typed shape. Blocks: pkg part of the CLI
stage (and pairs with A-1).

### B-3.

**現況（2026-12-27）**: ✅ 解消（Stage 0）: `std:path` に `canonicalize(path): string?` を追加（`eris_std_path_canonicalize`） Path canonicalization in `std:path`
The CLI canonicalizes paths to identity-compare files
(`eris-cli/src/main.rs:255, 451`; `pkg.rs:305, 409` use
`Path::canonicalize`). `std/path.ers` is pure string manipulation
(join/dirname/extname/normalize) with no filesystem resolution.
Needed: `canonicalize(path) -> string?` (resolving symlinks, `..`,
and making absolute) backed by libc `realpath`. Blocks: CLI stage
(module identity depends on it — the module linker keys modules by
canonical path).

### B-4.

**現況（2026-12-27）**: 未検証（必要になった時点で確認） Formatted float output parity (verify, then fill only if it bites)
Rust's `format!("{}", f64)` (shortest round-trip, Rust-style exponent
rules) is used in diagnostics and the MIR dump (`format!` 582 hits
overall). ErisScript number→string follows JS rules. Object-file
output is unaffected (floats are emitted as LLVM constants), but
diagnostic *text* and `--dump-mir` output can differ between stage0
and stage1 in edge cases, which would show up as noise in
differential diagnostic tests. Classified (b) as "std/runtime
formatting behavior to verify": the differential harness (PORT-PLAN)
must compare diagnostics; if mismatches appear, the fix is a
Rust-format-compatible float formatter used by the ported compiler's
own diagnostic paths — not a language change.

## (c) Port-arounds — no new capability needed

### C-1.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） `Result<T,E>` + `?` → `throw` for diagnostics, `T?` for absence
The dominant Rust idiom (parser alone has ~206 `?`-shaped hits;
codegen's helpers nearly all return `Result<_, CodegenError>`). The
error types are already data structs (`code`, `args`, `span`,
`message`), so: functions that fail with a diagnostic become
`T` + `throw` of the error object (caught at the same boundaries
where Rust matches on `Err`), and functions that fail with "not
there" become `T?`. The checker's `Vec<TypeError>` collection style
maps to an array accumulator field. Mechanical, but it is the
highest-volume transformation in the port.

### C-2.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Rust enums with payloads → discriminated unions / kind-tagged classes
49 enums, incl. `ExprKind` (20 variants), `StmtKind` (20), `Type`
(36), `MirOp` (86), `TokenKind` (101). ErisScript shape: a union of
object types with a literal discriminant field (the SPEC-sanctioned
discriminated-union form), or one class with a `kind` field plus
payload fields. `Box<T>` recursion (parser 33 hits) disappears —
class references are already heap references. Recommendation per
crate is in PORT-PLAN (AST/MIR benefit most from true unions;
TokenKind is kind-only and maps to a plain enum-like int + payload
fields on the Token class).

### C-3.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Structural equality and value-keyed maps must be hand-built
Rust derives `PartialEq/Eq/Hash` on `Type`, AST nodes, and layout
keys, then uses them as `HashMap` keys — codegen alone keys maps by
`(String, String, String)` tuples and a `LayoutKey` struct
(`eris-codegen/src/lib.rs:1024-1039`). ErisScript `Map` keys compare
objects by identity, so the port must (i) write explicit `typeEquals`
/ `typeHash` for the checker's `Type` (the checker compares types
structurally everywhere), and (ii) encode composite keys as strings
(the codebase already mangles names with `$` separators — the same
trick works for keys) or nested maps. No language change; real
design work in the checker and codegen stages.

### C-4.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Iterator chains → array callbacks or loops
937 adapter call sites (`map/filter/collect/fold/any/all/find/…`).
ErisScript arrays have typed `map/filter/reduce/find/some/every`
with contextual callback typing, which covers most chains 1:1; lazy
chains and `collect()` into `HashMap`/sorted vectors become explicit
loops. Closures (~1,300 pattern hits) map directly — ErisScript
closures share captured variables through heap cells, which matches
the `FnMut` capture style used throughout.

### C-5.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Interior mutability and borrows → plain mutable classes
`RefCell` (checker 2, runtime 9) and the 830 lifetime tokens are
ownership bookkeeping. ErisScript classes are mutable and
reference-counted; `&'ast MirClass` tables in codegen become ordinary
object references held in maps. The one discipline to keep: the
port must not introduce reference *cycles* that outlive a compile —
the cycle collector handles them, so this is a non-issue in practice.

### C-6.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） `format!` / `println!` / `vec!` / `assert!` macros
`format!` 582 hits → template literals (the compiler's own sources
already embed `${}`-style thinking in mangled names). `vec![…]` →
array literals, `assert!`/`panic!`/`unreachable!` (~330 hits) →
`throw new Error(...)`; in codegen many `unwrap()`s are LLVM-shape
assertions that become explicit checks with `CodegenError`.
`env!("CARGO_PKG_VERSION")` (`pkg.rs:582`) → a literal version
constant.

### C-7.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Output-order discipline (determinism) is a port rule, not a feature
stage1 == stage2 requires byte-identical object output. Rust
`HashMap` iteration is randomized per process, and the Rust code
already had to sort where it mattered (class IDs from sorted names,
`eris-codegen/src/lib.rs:11583`) — but at least one emission loop
iterates a map unsorted (class instances, `:11805`), meaning stage0's
own output order is not fully pinned today. Port rule: every
iteration that reaches emitted output goes over a sorted key list or
an insertion-ordered array; the differential harness compares stage0
vs stage1 output *semantically* (symbol/content level) until the
stage1 self-compile, where byte equality is the gate. No language
change needed — ErisScript `Map` iteration order is at least stable
for a given build — but the audit of emission-order sites is part of
the codegen stage.

### C-8.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） The checker's process-global C-function registry becomes explicit state
`register_c_function` (`eris-checker/src/lib.rs:170`) is a global
written by the CLI and read by the checker. In the port it becomes a
field on the checker context object threaded through `check()` —
the CLI stage owns the call-site changes. (Module-level mutable
state would also work; explicit state is cleaner and testable.)

### C-9.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Hand-rolled pkg hasher → same algorithm over bytes
`pkg.rs`'s hasher is a small hand-written FNV-style byte hasher
(`:90-148`), not a crypto dependency. Once A-1/B-2 provide bytes, the
algorithm ports line-for-line (uint64 wrapping arithmetic — build
the ported compiler with `--release` so wrap semantics match the
Rust release build; debug-mode overflow checks would panic on the
same inputs). Cache-key compatibility with existing stores is
preserved by keeping the algorithm identical.

### C-10.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） CLI's AST module linker ports as-is
`link_modules`/`rename_module` (`eris-cli/src/main.rs:664,1247`)
mutate the parsed AST in place and mangle names. Mutable classes
make this a direct port; it belongs to the CLI stage and is the main
reason the CLI is bigger than a thin driver. No gap — just don't
underestimate it in sizing.

### C-11.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） Runtime's Rust std facilities → libc through C interop (except A-5/A-6)
Allocator (`malloc/free/realloc`), `setjmp/longjmp` (longjmp is
already a locally-declared extern at `runtime/src/lib.rs:2045`;
generated code calls libc `setjmp` directly), time, fs, sockets-free
std glue, and the JSON parser (hand-written in the runtime) are all
expressible with Phase 9 `unsafe` + `ptr<T>` + `std:c`. The JSON
parser/string routines are ordinary (if careful) unsafe code.
Threads/atomics and regex are carved out as A-5/A-6 above.


### C-12.

**現況（2026-12-27）**: 移植規則として Stage 1〜4 で適用中・検証済み（各ステージの差分で確認） The LLVM and libclang C bindings are generated, not hand-written
inkwell's touched surface (INVENTORY, eris-codegen section) maps onto
the standard LLVM C API: `LLVMInt*Type`, `LLVMFunctionType`,
`LLVMAddFunction`, `LLVMAddGlobal`, `LLVMSet*` (initializer, linkage,
thread-local mode, alignment), the 48 `LLVMBuild*` operations,
`LLVMVerifyModule`, `LLVMRunPasses` (the new-PM entry inkwell's
`run_passes` wraps), `LLVMGetTargetFromTriple`,
`LLVMCreateTargetMachine`, `LLVMTargetMachineEmitToFile`,
`LLVMCreateEnumAttribute` (for `returns_twice`), and intrinsic
*declarations* — which need no special API: the port declares
functions named `llvm.sadd.with.overflow.i64` etc. directly, the
standard way to reference intrinsics in LLVM IR. All of these are
ordinary C functions declared in LLVM's own `llvm-c/*.h` headers, so
the binding layer is produced by pointing the existing Phase 9 header
import (eris-cheader) at those headers — the same trick cheader
itself uses for libclang's `clang-c/Index.h` (40 `clang_*` functions,
INVENTORY). The only non-plain-call item in either binding is
libclang's visitor callback, which is A-2. Writing the binding
*declarations* is therefore mechanical; the real codegen work is
re-expressing inkwell's typed value wrappers (`IntValue`,
`PointerValue`, `BasicValueEnum`, …) as raw `ptr<void>` handles with
discipline — a (c) transformation, but the largest single work item
in the codegen stage.

---

## Explicitly NOT gaps (checked, so they are not re-litigated)

- **Traits/interfaces**: the project defines no Rust traits and uses
  no `dyn`; there is no trait-object design to translate. Generic
  functions in project code are few (18 `fn name<…>` hits, mostly
  small helpers).
- **i128 host arithmetic**: `i128`/`u128` appear 7 times in compiler
  sources, all describing *target* types; ErisScript has `int128`.
- **Sorting**: `sort_by` with closures (12 sites) — ErisScript
  `Array.sort` takes a typed comparator.
- **Unicode identifiers**: covered by A-3 (classification) and A-1
  (byte access) — the lexer's byte loop itself is ASCII-fast-pathed
  and ports directly once bytes are readable.
- **Stack depth**: parser/checker/codegen recurse over AST depth in
  both implementations on the main thread; no new mechanism needed.
- **Binary writing of object files**: LLVM's TargetMachine writes
  the file through the C API (`LLVMTargetMachineEmitToFile`), so the
  port never writes object bytes itself.
