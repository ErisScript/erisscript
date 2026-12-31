# ErisScript Agent Rules

ErisScript is a statically typed language with JavaScript syntax that AOT-compiles to native code through LLVM 18. The compiler is fully self-hosted: the compiler, the standard library, and the runtime are all written in ErisScript itself.

## Stack
- Compiler: ErisScript (self-hosted), LLVM 18 backend via the LLVM C API. No VM, no JIT.
- Pipeline: checked AST → MIR → LLVM IR.
- Targets: Windows / Linux / macOS (x64, arm64), Android (Termux), wasm32 (browser), wasm32-wasip2.
- Packages: one machine-wide shared store for dependency sources and a shared, size-capped build cache. Never copy dependencies per project (not the Cargo way).
- SCM/CI: Git, GitHub (`ErisScript/erisscript`), GitHub Actions. CI bootstraps the compiler from the previous release binary; no Rust toolchain is involved.
- Site: https://erisscript.github.io/ (source: `ErisScript/ErisScript.github.io`)

## Language rules
- Surface syntax is JavaScript, exactly. Do not import notation from other languages. Type annotations are TS-style `: Type`.
- `any` is forbidden. `unknown` and every other dynamic type do not exist. If a type cannot be inferred, write it explicitly; inference failure is a compile error, never a dynamic fallback.
- Every type has two names for the same type: precise (`float64`, `int64`, `char32`, `stringview`) and JS (`number` = `float64`, `int` = `int64`, `char` = `char32`, `str` = `stringview`). Aliases are the identical type; mixing them never converts and never errors.
- `string` is an owned UTF-8 string; `str` is a borrowed view of one.
- Value types are declared with `struct` (fields only; no inheritance, no null).
- Semicolons are not required; follow JS ASI rules.
- Errors are `throw` / `try`-`catch` plus nullable `T?` only. There is no Result type. `?.` / `??` / `??=` work on `T?` and concern null only; there is no `undefined`.
- Memory is reference counting plus an automatic cycle collector; do not write `weak`.
- Low-level numeric behavior follows Rust/C: integer division truncates toward zero, `%` takes the dividend's sign, overflow is checked in debug builds and wraps in release builds. There is no built-in decimal type.

## Build & test
- `eris check <file.ers>`: module resolution and static type checking only.
- `eris build <file.ers> --release -o <out>`: compile to native or Wasm. With no file argument, builds from `eris.toml`.
- `eris run <file.ers> --release`: build and run.
- `eris test`: run tests (`std:test`).
- `eris fmt --write <files...>`: format before committing.
- Compiler itself: build with the previous release's `eris` binary (the bootstrap route used by `.github/workflows/ci.yml` and `release.yml`).

## Versions
- `eris.toml` is the single version source: the project version and the ErisScript version a package was made for both live there. Never add a separate version file.
- If a package's recorded ErisScript version differs from the compiler's, resolution prints a compatibility notice; it does not block.

## Branches
- `main` is the production branch. Releases are built from `main` by GitHub Actions; nothing lands on `main` except through `dev`.
- `dev` is the integration branch in front of `main`. Finished work collects in `dev` first and is verified there.
- Always cut a working branch from `dev` before making any change. Never commit directly to `dev` or `main`.
- Name the branch by kind: `feat/<slug>`, `fix/<slug>`, `docs/<slug>`, `enhance/<slug>`, `chore/<slug>` (contributors already work this way, e.g. `enhance/readme`).
- One branch per topic. Keep the branch current with `dev` while the work is in progress.

## Pull requests
- Open pull requests against `dev`, not `main`. Use the repository's PR template and issue forms.
- `dev` is merged into `main` only after `dev` has been verified problem-free. That merge is what runs Actions and produces a release.
- Title the PR like a commit subject in the repo's conventional style: `feat: ...`, `fix: ...`, `docs: ...`.
- The PR body states what changed, why, and how it was verified (the commands run and their results).
- When a change is user-visible, update `CHANGELOG.md` in the same PR.

## Agent identification
- When an AI agent writes on the owner's behalf — a PR body, an issue body, a comment, or a reply — the text opens by identifying the writer as the owner's agent (e.g. 「sofia-grosのagentです」), so readers can tell an agent wrote it, not the owner personally.

## Writing
- Commit messages follow the repo's conventional-commit subjects — `feat:`, `fix:`, `docs:`, `perf:`, `chore:`, with an optional scope (`feat(wasm32): ...`). One logical change per commit.
- Release notes and repo-facing documents are written in Japanese. `README.md` is the Japanese main text; `README.en.md` mirrors it.
- Code comments and identifiers are in English, as in the existing code.

## Docs
- `README.md` (Japanese) and `README.en.md` (English) carry only the project description — overview, purpose, language specification, examples — plus the link to `BENCH.md`. No development status.
- Internal working documents (spec, plan, and design notes) are not published; they stay local and gitignored.
