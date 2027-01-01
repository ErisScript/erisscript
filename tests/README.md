# ErisScript tests

Run everything with `./tests/run_tests.sh` from the repo root. It
builds the compiler and runtime first if they are missing.

## Language cases — `tests/cases/`

`<name>.ers` + `<name>.expected`: the program is compiled and run
through the real `eris run`; its exact stdout must equal the
`.expected` file.

A case that needs an extra native library at link time (e.g.
`std:sqlite`) adds a `<name>.link` file listing one library name
per line; the runner passes each as `--link <lib>` to `eris run`.

## Check-only fixtures — `tests/fixtures/`

Sources that must pass `eris check` (they use features that are
type-checked but not yet compiled to binaries).

## Error cases — `tests/errors/`

`<name>.<kind>.ers` + `<name>.<kind>.expected`, where the expected
file holds the **exact stderr** of the failing invocation:

| kind        | invocation              | must exit |
| ----------- | ----------------------- | --------- |
| `check`     | `eris check <file>`     | non-zero  |
| `check-ja`  | `eris check --lang ja <file>` | non-zero |
| `run`       | `eris run <file>`       | non-zero  |
| `run-ok`    | `eris run <file>`       | zero      |

Error cases run from inside `tests/errors/` so diagnostics name the
bare file (no directory prefix) and stack traces stay stable. They
pin the SPEC §7.5 diagnostic format: `file:line:col: error [E####]:
message`, the source line with a caret underline, `help:` lines,
exception stack traces, and panic locations.
