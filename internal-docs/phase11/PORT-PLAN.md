# Phase 11 — Staged port plan (Rust compiler → ErisScript compiler)

Basis: INVENTORY.md (what the Rust source uses) and GAPS.md (what
ErisScript lacks, classified). Order follows PLAN.md Phase 11:
inventory → lexer → parser → checker → MIR → codegen → (cheader, CLI)
→ stage1 == stage2 → std + runtime rewrite → Rust eliminated.
No port code is written in step 1; this plan is the contract for the
port lanes that follow.

## Ground rules for every stage

- **The Rust compiler (stage0) is the oracle.** A stage is done when
  the ErisScript implementation, compiled by stage0, agrees with the
  Rust implementation on the whole verification corpus — not when it
  merely compiles.
- **Differential harness first.** Each stage starts by building the
  comparison harness for its boundary (a canonical dump on both
  sides), because most boundaries are in-memory structures today.
- **Corpus**: every `.ers` file in the repo — `tests/cases/*.ers`
  (51 files / 65 cases incl. multi-file), `tests/errors/*.ers` (13),
  `tests/modules/`, `tests/fixtures/`, `std/*.ers` (11), `examples/`,
  the two stress programs — plus, from the parser stage on, the
  ported compiler's own `.ers` sources as they accumulate. The final
  corpus is the compiler's own source tree.
- **Coexistence model**: stages do *not* mix inside one process
  during the transition. The Rust CLI remains the only driver; a
  ported stage runs as a separate ErisScript program (compiled by
  stage0) that reads the stage's input in the harness's serialized
  form and writes the stage's output, and the harness diffs it
  against the Rust stage's output on the same input. This is a
  testing scaffold, not the final architecture: once the CLI itself
  is ported (Stage 7), the stages link as ordinary ErisScript
  modules in one program and the scaffolds are deleted. The one
  boundary that needs no scaffold is MIR, which already has a
  canonical text form (`MirProgram::dump()`, `eris-mir/src/lib.rs:1004`).
- **Determinism rule (GAPS C-7)** applies from the first stage:
  anything that reaches compared output is produced in sorted or
  insertion order, never raw map order.
- Relative sizes below are production LOC of the Rust original
  (INVENTORY) × a difficulty factor for the dominant transformation;
  the ErisScript result is expected at roughly 0.8–1.1× the Rust line
  count (less ownership ceremony, more explicit equality/if-chains).

## Stage 0 — Fill the blocking gaps (before any port stage)

| Item | Gap | Blocks |
|---|---|---|
| String byte access: bytes view/copy, byte-at, bytes→string, `char32`↔code-point | A-1 | lexer, parser, cheader, pkg |
| Unicode classification for `char32` (alphabetic/alphanumeric/whitespace, range-table exact vs Rust `char`) | A-3 | lexer |
| Union exhaustiveness checking in `switch` (or throwing-default discipline + a checker lint) | A-4 | parser onward |
| `std:process` child processes: spawn(argv, {env?, cwd?}), wait→exit code, captured stdout/stderr | B-1 | CLI |
| `std:fs` byte IO + typed stat (size, mtime) | B-2 | CLI/pkg |
| `std:path` canonicalize (libc `realpath`) | B-3 | CLI |
| C callback support (address of an ErisScript function + user-data pointer) | A-2 | cheader |

Verification: each item lands with language tests in `tests/cases`
and, for A-3, a differential identifier corpus (generated identifier
strings across Unicode ranges lexed by stage0's lexer vs the table).

## Stage 1 — Lexer (eris-lexer, ~955 LOC × 1.0)

- **Contract**: in `source: string`; out `Token[]` + `LexError[]`
  (`tokenize`, `eris-lexer/src/lib.rs:190`). Diagnostics rendering
  (`diag.rs`) ports with it — it is shared by all stages.
- **Representation decision (pilot for the whole port)**: `TokenKind`
  (101 variants, almost all payload-free) becomes an enum-like int
  kind on a `Token` class with payload fields; diagnostics keep their
  `{code, args, span, message}` class shape. This is the cheapest
  place to validate the C-2 representation rules before the AST.
- **Port notes**: byte loop over the A-1 byte view (the Rust lexer is
  byte-based; do not rewrite it char-based — column counting is by
  char and the Rust code already separates the two concerns).
- **Verification**: canonical token dump (kind + span + payload) for
  the full corpus, byte-identical between Rust and Eris lexers;
  error cases produce identical coded diagnostics (code, span,
  message) including `--lang ja`.

## Stage 2 — Parser (eris-parser, ~3,053 LOC × 1.1)

- **Contract**: in `source: string` (it lexes internally via Stage 1);
  out `Program` AST or `ParseError[]` (`parse`, `eris-parser/src/lib.rs:640`).
- **Representation**: AST nodes as discriminated unions (C-2) —
  `ExprKind` 20 variants, `StmtKind` 20, plus patterns and type
  expressions; `Box` recursion becomes plain references.
- **Verification**: no canonical AST dump exists today, so the stage
  adds one (S-expression form, span-annotated) to *both*
  implementations as harness tooling, then diffs over the corpus.
  Fallback/cross-check: lower both ASTs with the Rust MIR lowerer
  (adapting its input is *not* allowed — the S-expr dump is the
  honest route). Error corpus: identical error lists.

## Stage 3 — Checker (eris-checker, ~8,402 LOC × 1.3 — hardest of the front-end stages)

- **Contract**: in `Program`; out `CheckOutput` — error list plus the
  per-expression type map and declaration tables the lowerer consumes
  (`check_with_output`, `eris-checker/src/lib.rs:482`).
- **Port notes**: the structural-equality core (C-3) lands here:
  `typeEquals`/`typeHash` for the 36-variant `Type`, composite map
  keys encoded as mangled strings. The global C-function registry
  becomes a field of the checker context (C-8). Name mangling and
  signature rendering (527 string-op sites) port to template literals
  and `+=` accumulation.
- **Verification**: for every corpus file — identical error lists
  (code + span + rendered message, both languages), and a serialized
  dump of the type map (span → type string) diffed exactly. The
  checker's own 62 Rust unit tests are re-expressed as `.ers` test
  programs driving the ported checker as a library.

## Stage 4 — MIR (eris-mir, 10,741 LOC × 1.1; four sub-stages)

- **4a data model + types** (`lib.rs` 1,072 + `types.rs` 733):
  `MirOp` (86 variants) as discriminated unions; `c_layout`/
  `elem_layout` port bit-exact (layouts decide object output).
  Verification: layout unit cases (the C-layout corpus from Phase 9)
  + `dump()` of hand-built programs.
- **4b lowerer** (`lower.rs` 7,580): in `Program + CheckOutput`; out
  `MirProgram`. Verification: **`--dump-mir` text equality** over the
  whole corpus — the strongest boundary in the system, no new
  tooling needed.
- **4c rc_opt** (662) and **4d async_lower** (694): in/out
  `MirProgram`; verification by dump equality after each pass, plus
  the async language tests end-to-end.

## Stage 5 — Codegen (eris-codegen, ~16,300 LOC × 1.4 — the largest stage)

- **Pre-work**: generate the LLVM C API binding by running the
  existing header import over LLVM 18's `llvm-c/*.h` (GAPS C-12);
  hand-write only the thin handle layer (context/module/builder as
  classes holding `ptr<void>`).
- **Contract**: in `MirProgram + CompileOptions`; out an object file
  (written by `LLVMTargetMachineEmitToFile` — the port never touches
  object bytes) or `CodegenError`.
- **Port notes**: inkwell's typed wrappers (`IntValue`,
  `PointerValue`, `BasicValueEnum`, `BasicTypeEnum`) become raw
  handles + a small internal value class; the ~20 `HashMap` tables
  port with C-3 key encoding and C-7 ordering discipline (this is
  where unsorted emission at `lib.rs:11805` gets pinned). Intrinsics
  are declared by name (`llvm.sadd.with.overflow.i64`, …); the
  `returns_twice` attribute on `setjmp` goes through
  `LLVMCreateEnumAttribute`.
- **Verification, in order**: (i) MIR-dump-identical inputs produce
  modules whose **LLVM IR text** (`LLVMPrintModuleToString`) is
  identical — IR text is the practical equality level while stage0's
  own emission order is not fully pinned; (ii) objects linked and run
  through the full language suite; (iii) only at Stage 8 does byte
  equality of objects become the gate.

## Stage 6 — C header import (eris-cheader, 929 LOC × 1.2)

- **Contract**: in header path + include dirs; out `CHeaderModule`
  (declaration text + layouts) (`parse_header`, `eris-cheader/src/lib.rs:683`).
- **Port notes**: libclang binding generated from `clang-c/Index.h`
  like Stage 5's LLVM binding; the visitor pattern needs A-2
  (callback + client data). The `#define` constant evaluator is a
  small recursive-descent parser and ports directly.
- **Verification**: declaration-text equality over a header corpus —
  libc headers used by the test suite (`string.h`, `stdio.h`,
  `math.h`, …) and SDL2's `SDL.h` (824 functions in Phase 9
  measurement), including the recorded skip lists
  (`ERIS_C_NOTES=1` output must match).

## Stage 7 — CLI + pkg (eris-cli, 2,669 LOC × 1.1)

- **Contract**: the `eris` command itself — `check` / `build` /
  `run`, `--shared`, `--dump-mir`, `--lang`, `pkg resolve`,
  `cache status|prune|clear`.
- **Port notes**: the module linker (`link_modules`/`rename_module`)
  is the substance of this stage (C-10); the linker driver and
  `eris run` ride on B-1; runtime auto-build still invokes `cargo`
  during the transition (it disappears at Stage 10 when the runtime
  is ErisScript). pkg's hasher ports byte-exact (C-9) so existing
  stores/caches stay valid.
- **Verification**: the full language suite (65 cases + 13 error
  cases) executed end-to-end by the ported CLI; `verify_m2.sh`,
  `verify_m4.sh`, `verify_pkg.sh` equivalents green; side-by-side
  CLI behavior table (exit codes, stderr text) against stage0 on the
  corpus, including failure cases.

## Stage 8 — Self-host gate (PLAN Phase 11 completion condition)

1. stage0 compiles the ported compiler → **stage1**.
2. stage1 compiles the ported compiler's own sources → **stage2**.
3. Gate: **stage1 == stage2 byte-identical** (the PLAN completion
   condition). Then stage1 compiles the whole corpus and the full
   language suite runs under stage2-produced binaries.
4. BENCH.md re-collection happens here (per the owner's rule:
   release-built compiler, `--release` programs — and the file's
   numbers are replaced wholesale, as its header already states).

## Stage 9 — std rewrite (SPEC §8.5)

- The `declare function` sheets stay as the binding layer; the
  ErisScript-implemented parts grow: `std:path` (already Eris),
  `std:test` (already Eris), plus the pure parts of fs/io/json that
  are currently Rust-side convenience wrappers. Anything whose
  implementation is a runtime export moves to Stage 10's accounting.
- Verification: std's own examples + the language suite (which
  exercises std heavily) under the Stage 8 compiler.

## Stage 10 — Runtime rewrite (runtime, ~5,312 LOC × 1.6 — highest risk)

Sub-stages by area (INVENTORY runtime section), each keeping the
`eris_*` C ABI identical so generated code does not change:

- **10a std glue**: fs/os/process/time/math bindings → libc via C
  interop (C-11). Includes the B-1 spawn implementation's native
  side if it landed as a runtime export.
- **10b data core**: strings, arrays, Map/Set, printing/formatting,
  JSON — careful `unsafe` code over the existing 48-byte header
  layout (the layout is ABI with already-generated code; it does
  not change).
- **10c memory core**: allocator interface, retain/release, cycle
  collector, mark_shared, op locks.
- **10d exceptions + scheduler**: handler stack/longjmp, frame
  stack, worker pool, promises/channels — needs A-5 (pthreads +
  atomics surface) decided and built first.
- **10e regex**: A-6 decision (PCRE2 binding vs. ErisScript engine)
  implemented; std:regex semantics pinned by tests before the swap.
- Verification per sub-stage: the full language suite + both stress
  programs (checksums 6292890 / 5994450, RSS at baseline) +
  `verify_m2/m4/pkg`, with the *unported remainder* of the runtime
  still linked — the ABI boundary is what makes sub-staging
  possible: an ErisScript-compiled object exporting `eris_*` C
  functions can replace the Rust staticlib piece by piece only if
  duplicate symbols are managed; in practice each sub-stage replaces
  the whole staticlib build recipe, with the Rust original kept as
  the differential oracle via the test suite.

## Stage 11 — Rust removal

- Delete `compiler/` Rust workspace and `runtime/` Rust crate; the
  build recipe becomes: stage-current compiler + LLVM + libclang
  only. Repo contains no Rust (PLAN completion condition).
- Final verification: clean-room build from the ErisScript sources
  alone, full suite, BENCH.md replaced (Stage 8 numbers stand unless
  the runtime rewrite moved them — re-collect if Stage 10 landed
  after Stage 8's measurement).

## Size summary (relative)

| Stage | Rust LOC | Factor | Dominant risk |
|---|---:|---:|---|
| 0 gaps | — | — | A-3 exactness, A-4 checker work |
| 1 lexer | 955 | 1.0 | representation pilot |
| 2 parser | 3,053 | 1.1 | union representation at scale |
| 3 checker | 8,402 | 1.3 | structural equality, key encoding |
| 4 MIR | 10,741 | 1.1 | volume; dump equality keeps it honest |
| 5 codegen | 16,300 | 1.4 | raw LLVM handles, ordering discipline |
| 6 cheader | 929 | 1.2 | C callback (A-2) |
| 7 CLI+pkg | 2,669 | 1.1 | module linker, process surface |
| 8 self-host gate | — | — | byte-equality debugging |
| 9 std | (std/*.ers + runtime glue) | 1.0 | — |
| 10 runtime | 5,312 | 1.6 | threads/atomics (A-5), regex (A-6) |

**Proposed first port stage: Stage 1 (lexer)**, immediately after
the two Stage 0 items it needs (A-1 bytes, A-3 classification). It
is the smallest pure boundary in the system, it pilots the
representation decisions every later stage reuses, and its
differential (token dump) is trivially exact.
