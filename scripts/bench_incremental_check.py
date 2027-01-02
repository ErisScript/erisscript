#!/usr/bin/env python3
"""Benchmark incremental `eris check` across unchanged, 1-line body edit, and public-type change (v1.5.3 Stage 5)."""

from __future__ import annotations

import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def bench_ms(cmd: list[str], env: dict[str, str], runs: int = 5) -> float:
    samples = []
    for _ in range(runs):
        t0 = time.perf_counter()
        subprocess.run(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        samples.append((time.perf_counter() - t0) * 1000.0)
    return statistics.median(samples)


def main(argv: list[str]) -> int:
    eris = argv[1] if len(argv) >= 2 else os.environ.get("ERIS", "eris")
    with tempfile.TemporaryDirectory(prefix="eris-inc-bench-") as td:
        root = Path(td)
        cache_dir = root / "cache"
        env_c = {**os.environ, "ERIS_BUILD_CACHE": str(cache_dir)}
        env_n = {**os.environ, "ERIS_NO_CACHE": "1"}

        # Generate a 12-module project so differences are clearly measurable.
        imports = []
        calls = []
        for i in range(12):
            f = root / f"mod{i}.ers"
            f.write_text(
                f"export function f{i}(x: int): int {{\n  let s = x;\n  for (let k = 0; k < 5; k++) {{ s += k; }}\n  return s + {i};\n}}\n",
                encoding="utf-8",
            )
            imports.append(f'import {{ f{i} }} from "./mod{i}.ers";')
            calls.append(f"f{i}(acc)")
        main_f = root / "main.ers"
        lines = imports + ["let acc = 0;"] + [f"acc = {c};" for c in calls] + ["console.log(acc);"]
        main_f.write_text("\n".join(lines) + "\n", encoding="utf-8")

        cold_ms = bench_ms([eris, "check", str(main_f)], env_n, runs=3)
        # Prime cache
        subprocess.run([eris, "check", str(main_f)], env=env_c, check=True)
        warm_ms = bench_ms([eris, "check", str(main_f)], env_c, runs=5)

        mod0 = root / "mod0.ers"
        mod0.write_text(
            "export function f0(x: int): int {\n  let s = x + 1;\n  for (let k = 0; k < 5; k++) { s += k; }\n  return s;\n}\n",
            encoding="utf-8",
        )
        t0 = time.perf_counter()
        subprocess.run([eris, "check", "--explain", str(main_f)], env=env_c, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True)
        body_ms = (time.perf_counter() - t0) * 1000.0

        mod0.write_text(
            "export function f0(x: string): string {\n  return x;\n}\n",
            encoding="utf-8",
        )
        t1 = time.perf_counter()
        subprocess.run([eris, "check", "--explain", str(main_f)], env=env_c, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        api_ms = (time.perf_counter() - t1) * 1000.0

        print(f"cold (ERIS_NO_CACHE=1): {cold_ms:.1f} ms")
        print(f"unchanged (cached):     {warm_ms:.1f} ms")
        print(f"1-line body edit:       {body_ms:.1f} ms")
        print(f"public-type change:     {api_ms:.1f} ms")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
