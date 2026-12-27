> 注: これは 2026-12-26 時点の棚卸しスナップショット。以後の進捗・現況は PLAN.md と GAPS.md の現況注記が正。

# Phase 11 Step 1 — Inventory of the Rust compiler source

Measured 2026-12-26 against `~/workspace/js-native-language` HEAD (post Phase 10.5).
Method: `wc -l` per file; "production LOC" subtracts the trailing `mod tests`
block where one exists (lexer/parser/checker/runtime). Construct counts are
regex counts over the sources (cited per crate); they are magnitudes, not
exact AST counts. No compiler files were modified.

## Totals

| Crate | Files | Total LOC | Production LOC | External deps |
|---|---|---:|---:|---|
| eris-lexer | `crates/eris-lexer/src/lib.rs`, `diag.rs` | 1,106 | ~955 | none |
| eris-parser | `crates/eris-parser/src/lib.rs` | 3,398 | ~3,053 | eris-lexer |
| eris-checker | `crates/eris-checker/src/lib.rs` | 9,494 | ~8,402 | eris-lexer, eris-parser |
| eris-mir | `lib.rs`, `types.rs`, `lower.rs`, `rc_opt.rs`, `async_lower.rs` | 10,741 | 10,741 | lexer, parser, checker |
| eris-codegen | `crates/eris-codegen/src/lib.rs` (+ `src/bin/llvm_hello.rs` experiment) | 16,306 | ~16,300 | inkwell 0.7 (LLVM 18.1), lexer, parser, checker, mir |
| eris-cheader | `crates/eris-cheader/src/lib.rs` (+ `examples/dump.rs`) | 929 | 929 | clang-sys 1 (libclang 18, runtime loading) |
| eris-cli | `crates/eris-cli/src/main.rs`, `pkg.rs` | 2,669 | 2,669 | all crates above |
| runtime | `runtime/src/lib.rs` | 5,948 | ~5,312 | regex 1 |
| **Total** | | **50,591** | **~48,360** | |

The only third-party code in the whole system is **inkwell**, **clang-sys**,
and the **regex** crate (runtime only). The project defines **zero Rust
traits** of its own (grep for `trait <name>` over all sources: no hits) and
uses **no `dyn` polymorphism** — all polymorphism is enums + a handful of
generic functions. This is the single most port-friendly fact in the tree.

Cross-cutting construct totals (regex counts, all crates + runtime):
`match` 946, enum declarations 49, struct declarations ~160, closures ~1,300
hits (pattern also matches some `|` operators), iterator adapters
(map/filter/collect/fold/…) 937, `format!` 582, `HashMap` 266 mentions,
`HashSet` 110, `Option<…>` 365, `Box<…>` 41, `RefCell` 11, `derive` 117,
`unwrap/expect/panic!/unreachable!` ~330, `unsafe` blocks: 74 in compiler
crates (concentrated in cheader, 41) and 1,047 in the runtime.

Error handling shape everywhere: errors are already plain data structs with
`code: &'static str`, `args: Vec<(String, String)>`, `span`, `message`
(e.g. `eris-parser/src/lib.rs:41`, `eris-codegen/src/lib.rs:148`), returned
as `Result<T, E>` or collected in `Vec<E>`. Diagnostics are rendered through
the shared catalog in `eris-lexer/src/diag.rs` (282 LOC).

---

## eris-lexer (~955 production LOC)

- Entry point: `pub fn tokenize(source: &str) -> (Vec<Token>, Vec<LexError>)`
  (`lib.rs:190`). `diag.rs` renders coded diagnostics (file:line:col +
  source line + caret + help) with a message catalog and `--lang` support.
- Data: `TokenKind` enum with **101 variants** (`lib.rs:25`); tokens carry
  span + `newline_before` (for ASI).
- Technique: works on the source as **`&[u8]` bytes** (`lib.rs:177`
  `src: &'a [u8]`, `:192` `source.as_bytes()`), byte-pattern matching
  (`b'0'..=b'9'`), and decodes a UTF-8 `char` only where needed
  (`current_char()`, `lib.rs:320`). Identifier start/continue use full
  Unicode `char::is_alphabetic` / `is_alphanumeric` (`lib.rs:667,671`).
- Constructs: `match` 9, closures 22 hits, `Vec` heavy, string ops 12.
  No HashMap, no IO, no generics of its own. The smallest, most
  self-contained crate — pure `string -> Token[] + LexError[]`.

## eris-parser (~3,053 production LOC)

- Entry point: `pub fn parse(source: &str) -> Result<Program, Vec<ParseError>>`
  (`lib.rs:640`); it lexes internally.
- Data: the AST. **25 enums** in one file, incl. `ExprKind` (20 variants,
  `lib.rs:340`), `StmtKind` (20, `:130`), `TypeExprKind` (8, `:542`),
  `Pattern`, operator enums. Recursive nodes use `Box<…>` (33 mentions).
- Technique: recursive descent with a token cursor; `Result<…>?` propagation
  is dense (~206 regex hits for `?`-shaped tokens). 44 `derive`s
  (Clone/Debug/PartialEq on AST nodes — used by its 23 unit tests).
- Constructs: `match` 35, `format!` 8, string ops 69, closures 40 hits.
  No HashMap in the parser proper.

## eris-checker (~8,402 production LOC)

- Entry points: `pub fn check(program) -> Vec<TypeError>` (`lib.rs:477`),
  `check_with_output(program) -> CheckOutput` (`:482`). `CheckOutput`
  carries the per-expression type map and declaration tables the MIR
  lowerer consumes.
- Data: `pub enum Type` with **36 variants** (`lib.rs:191` — all int/float
  widths, `Char32`, `String`, `StringView`, `Array`, `Map`, `Set`, `Tuple`,
  `Function`, `Nullable`, `Object`, `Named`, `Union`, `Pointer`, `CString`,
  `ValueStruct`, `TypeVar`, …). Types are compared **structurally**
  (derived `PartialEq`) and used as `HashMap` values/keys.
- Technique: one big `Checker` struct with scope stacks (`Vec<HashMap>`),
  monomorphization bookkeeping, flow narrowing. Heaviest string user in
  the compiler (string ops 527, `format!` 159): name mangling (`m{i}$…`
  module prefixes, generic instantiation names), signature rendering.
- Notable: a **process-global mutable registry** for C functions,
  `pub fn register_c_function(merged_name, variadic)` (`lib.rs:170`),
  written by the CLI before checking and read during checking.
- Constructs: `match` 271, iterator adapters 250, `HashMap` 62, `HashSet`
  29, closures ~329 hits, `RefCell` 2, `?` ~51. No traits, one generic fn.

## eris-mir (10,741 LOC, 5 files)

- `lib.rs` (1,072): MIR data model — `MirOp` enum with **86 variants**
  (`lib.rs:473`), `MirStmtKind` 15 (`:327`), `MirTermKind` 9 (`:384`),
  basic blocks, `MirProgram::dump()` (`:1004`, the `--dump-mir` text form).
- `lower.rs` (7,580): AST→MIR lowering, entry
  `pub fn lower_program(...)` (`lower.rs:7418`). `match` 154, `HashMap` 50,
  `?` ~201 hits. Consumes the checker's output (types resolved
  structurally from signatures).
- `types.rs` (733): the shared type/layout algebra — `elem_layout`,
  `c_layout` (C-compatible struct layout), used by codegen and cheader.
- `rc_opt.rs` (662): the RC elision pass over MIR (whole-body profiles).
- `async_lower.rs` (694): async functions → state machines (create/poll).
- No IO, no process access; pure transformations `CheckedProgram ->
  MirProgram`. `format!` 116 in `lib.rs` is almost all `dump()` rendering.

## eris-codegen (~16,300 LOC — the largest crate)

- Entry points: `compile_to_object` / `compile_to_object_with_options`,
  `compile_shared_object[_with_options]` (`lib.rs:359-388`), with
  `CompileOptions` (`:325`) and `host_triple()` (`:347`). Output is an
  object file written by LLVM's TargetMachine (`write_to_file`,
  `lib.rs:539`); linking is the CLI's job.
- Consumes `MirProgram`; holds ~20 `HashMap` tables of LLVM handles
  (`vars`, `globals`, `runtime_fns`, `class_decls`, `layouts`,
  `method_fns: HashMap<(String,String,String), MethodInfo>`,
  `generic_fns: HashMap<(usize,String), FnInfo>`, … `lib.rs:950-1040`).
  AST/MIR are held by reference (`&'ast MirClass` etc. — 192 lifetime
  tokens); in the port these become ordinary references.
- Determinism note: class IDs are assigned from **sorted** class names
  (`lib.rs:11583` `names.sort()`), but class instance emission iterates
  `class_decls` in map order (`lib.rs:11805`) — see GAPS C-7.
- IR style: memory-based locals (alloca/load/store; **no hand-built phi
  nodes** — `build_phi`/`add_incoming` have zero hits), so SSA construction
  is delegated to the LLVM pass pipeline (`run_passes`, `lib.rs:532`).
- inkwell surface actually touched (this is what the LLVM C API binding
  must cover — see GAPS C-12):
  - Types: `i8/i16/i32/i64/i128` + custom-width int, `f32/f64`, bool,
    void, opaque pointer, struct types, function types (incl. vararg).
    Counts: `context.i64_type()` 156, `i8_type()` 35, `f64_type()` 31, …
  - Builder: **48 distinct `build_*` methods**; top: `position_at_end`
    234, `build_store` 116, `build_int_compare` 114,
    `build_unconditional_branch` 105, `build_load` 84,
    `build_conditional_branch` 71, `build_return` 33, `build_int_add` 30,
    `build_call` 26, `build_ptr_to_int` 20, `build_and` 18,
    `build_select` 16, int extend/truncate ~36, `build_indirect_call` 7,
    `build_switch` 4, `build_gep` 3, `build_extract_value` 5,
    `build_insert_value` 2, `build_memcpy` 1, float arith/cmp/casts ~35,
    shifts ~15.
  - Module: `add_function`, `get_function`, `add_global`,
    `set_triple`, `verify`; globals get `set_initializer`, `set_linkage`
    (Internal/Private), `set_alignment`, `set_thread_local_mode`
    (InitialExec — the §7.5 frame stack, `lib.rs:1593-1603`).
  - Attributes: one named enum attribute — `returns_twice` on the
    `setjmp` declaration (`lib.rs:3010-3017`).
  - Intrinsics, by name only: `llvm.{sadd,ssub,smul,uadd,usub,umul}.with.overflow.*`
    (`lib.rs:5025`), `llvm.floor/ceil/fabs/sqrt/trunc` (`lib.rs:5782`),
    `llvm.memcpy` (via `build_memcpy`).
  - Targets/passes: `Target::from_triple`, `create_target_machine`
    (opt level, reloc, code model; `lib.rs:424-443`),
    `TargetMachine::get_default_triple`, `run_passes("default<O…>")`,
    `write_to_file(FileType::Object)`.
- Constructs: `match` 278, `format!` 181, `HashMap` 104, `?` is the
  dominant error idiom (the regex count 2,173 includes `?.`/`??` in
  *generated-program* string literals — the real density is "most
  fallible helpers return `Result<_, CodegenError>`"), `unwrap/expect/
  panic!` ~179 (the highest in the compiler — many are
  "cannot happen" LLVM-shape assertions).

## eris-cheader (929 LOC)

- Entry point: `pub fn parse_header(path, include_dirs) ->
  Result<CHeaderModule, String>` (`lib.rs:683`); consumed only by the CLI
  (`eris-cli/src/main.rs:461`).
- Wraps libclang through clang-sys: **40 distinct `clang_*` functions**
  (index/translation-unit lifecycle, cursor kind/spelling/type/extent,
  `clang_visitChildren`, tokenize, sizes/alignments/offsets,
  enum constant values). Types: `CXCursor`, `CXType`, `CXString`,
  `CXToken`, ~45 `CX*` enum constants.
- **One hard C-callback use**: `clang_visitChildren` is driven by an
  `extern "C" fn collect(...)` callback with a `CXClientData` pointer
  (`lib.rs:111-133`).
- Output: ErisScript declaration text + struct layouts, using the shared
  C-layout algorithm in `eris-mir/src/types.rs`. `unsafe` 41 hits — the
  densest unsafe user among the compiler crates, all at the libclang
  boundary. Constant-expression evaluation for `#define`s is a small
  hand-written recursive-descent evaluator (`lib.rs:557+`).

## eris-cli (2,669 LOC)

Not just a driver — it owns three subsystems:

- `main.rs` (1,966): the pipeline (`frontend()` `:174` → `lower()` `:1465`
  → codegen → link), **the source-level module linker**
  (`link_modules` `:1247`, `rename_module` `:664` — AST rewriting with
  `m{i}$` name mangling), std-file and runtime discovery
  (`find_std_file` `:1368`, `find_runtime` `:1389`), C-header search
  (`find_c_header` `:577`), diagnostic reporting with source registry
  (`report_with_source` `:120`), and **the linker driver**:
  `link_with_lld` (`:1585`) / `link_with_cc` (`:1643`) spawn `ld.lld`/`cc`
  via `std::process::Command`. Other `Command` uses: auto-building the
  runtime with `cargo` (`:1436`), probing linker availability with
  `--version` capturing output (`:1542`), and executing the produced
  binary for `eris run` (`:1941`). Uses `std::fs::canonicalize`
  (`:255`, `:451`), env vars (`ERIS_*`, 16 hits), `std::env::args`.
- `pkg.rs` (703): the shared-store package tooling — manifest parsing,
  store/cache layout under `$ERIS_HOME`, a **hand-rolled byte hasher**
  over file contents (`Hasher` with `write_part`, `:90-148`; tree hashing
  `hash_tree` `:136`), LRU cache eviction using file mtimes and a
  `SystemTime::now()` unix timestamp (`:80`), recursive directory walks,
  tree copying, and `git clone` via `Command` (`:335`).

## runtime (~5,312 production LOC, one file)

A Rust `staticlib` exporting **~181 `extern "C"` functions** (all named
`eris_*`), linked into every compiled program. Functional areas
(by export prefix): `std` bindings 33 (fs/os/process/time/json glue),
`json` 25, `str` 19, `print` 14, `map` 10, `array` 8, `task` 6,
`promise` 6, `panic` 6, `frame` 6, `math` 5, `throw`/`exc` ~6,
`channel` 4, plus the core: retain/release, cycle collector, op locks.

- Heap core (lines ~125-1070): 48-byte object header (refcount, tag,
  registry links, flags), RC + registry-based cycle collector running
  every 4096 allocations, deep `mark_shared`, striped reentrant op locks
  (`std::sync::Mutex`/`Condvar`, `AtomicU64::from_ptr` on header words).
- Strings/arrays/maps (~1040-3000): capacity-aware strings (the Phase
  10.5 in-place append), arrays with per-kind element layouts, Map/Set
  hash tables, printing/formatting (`format_element` — the known
  `[ ?, ? ]` gap for structured elements lives at `lib.rs:2315`).
- Exceptions (~1837-2185): handler stack + libc `setjmp`/`longjmp`
  (longjmp declared locally at `:2045`; generated code calls libc
  `setjmp` directly), §7.5 frame stack accessors.
- std bindings (~3007-4600): fs (text), os/process (args/env/cwd/exit/
  pid — **no child-process spawn**), time, JSON parse/stringify, math
  via libc, and **std:regex implemented with the Rust `regex` crate**.
- Scheduler (~4600-5312): worker pool over `std::thread::spawn`
  (`:4639`), `Mutex<SchedState>` + `Condvar` in a `OnceLock` (`:4606`),
  promise/channel machinery, deadlock detection.
- Low layer facts: allocator is libc `malloc/free/realloc` reached
  through Rust's global allocator; atomics are Rust `std::sync::atomic`;
  threads are `std::thread`. `unsafe` 1,047 hits — essentially the whole
  file is the unsafe layer of the language.
- Its own unit tests: 635 LOC from `mod tests` at `:5313` (21 tests).

## std (ErisScript side, for reference)

`std/*.ers`: `path.ers`, `test.ers` are pure ErisScript; the rest are
`declare function` binding sheets over runtime exports (fs 12 declares,
os 5, process 5, regex 5, time 3, io 3, c 4, channel 1, json 1).
`std:process` as shipped exposes only `args`, `env`, `envOr`, `cwd`,
`exit`, `pid` (`std/process.ers`) — SPEC §8.2 promises child-process
support that does not exist yet (see GAPS B-1).
