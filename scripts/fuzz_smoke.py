#!/usr/bin/env python3
"""Deterministic crash-regression / fuzzing smoke runner for `eris check`.

Feeds malformed, deeply nested, truncated, and invalid-UTF-8 inputs to `eris check`
and fails if the compiler crashes (signal / abort / segfault) or hangs.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

CRASH_EXIT_CODES = {134, 139, 137, 138, 136, 132}

CASES: list[tuple[str, bytes]] = [
    ("empty", b""),
    ("null_bytes", b"\x00\x01\x02\xff\xfe"),
    ("invalid_utf8", b"const s: string = \"\xc0\xaf\xfe\xff\";\n"),
    ("unclosed_string", b"const s = \"hello"),
    ("unclosed_template", b"const s = `${1 + "),
    ("unclosed_comment", b"/* unclosed comment\nfunction f() { return 1; }"),
    ("deep_parens", b"const x = " + b"(" * 200 + b"1" + b")" * 200 + b";\n"),
    ("deep_braces", b"function f(): void { " + b"if (true) { " * 120 + b"}" * 120 + b" }\n"),
    ("deep_arrays", b"const a = " + b"[" * 120 + b"1" + b"]" * 120 + b";\n"),
    ("huge_int", b"const x: int = " + b"9" * 400 + b";\n"),
    ("huge_ident", b"const " + b"a" * 4096 + b": int = 1;\n"),
    ("bad_generics", b"class A<T extends U<V<W<>>> { x: T }\n"),
    ("bad_jsx", b"function f() { return <div><span>{1+</span></div>; }\n"),
    ("bad_match", b"function f(x: int) { match (x) { [a, b, => 1 } }\n"),
    ("bad_import", b"import { } from \"../../../../etc/passwd\";\n"),
    ("truncated_fn", b"export async function "),
    ("many_params", b"function f(" + b", ".join(f"p{i}: int".encode() for i in range(256)) + b"): void {}\n"),
    ("bad_struct_op", b"struct V { x: int } function __op_V_add(a: V): V { return a; }\n"),
    ("bad_regex", b"const r = /[unclosed/g;\n"),
    ("random_punct", b"~!@#$%^&*()_+-=[]{}|;':\",./<>?\n" * 10),
]


def main(argv: list[str]) -> int:
    eris = argv[1] if len(argv) >= 2 else os.environ.get("ERIS", "eris")
    timeout_s = float(argv[2]) if len(argv) >= 3 else 10.0
    failures = 0
    with tempfile.TemporaryDirectory(prefix="eris-fuzz-") as td:
        for name, payload in CASES:
            src = Path(td) / f"{name}.ers"
            src.write_bytes(payload)
            try:
                proc = subprocess.run(
                    [eris, "check", str(src)],
                    capture_output=True,
                    timeout=timeout_s,
                )
            except subprocess.TimeoutExpired:
                print(f"FAIL [timeout] {name}")
                failures += 1
                continue
            if proc.returncode < 0 or proc.returncode in CRASH_EXIT_CODES:
                print(f"FAIL [crash rc={proc.returncode}] {name}")
                if proc.stderr:
                    print(proc.stderr.decode("utf-8", errors="replace")[:400])
                failures += 1
            else:
                print(f"OK [rc={proc.returncode}] {name}")
    print(f"fuzz_smoke: {len(CASES) - failures}/{len(CASES)} cases clean")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
