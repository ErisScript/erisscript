#!/usr/bin/env python3
"""Measure compiler emit time, std cold release builds, and warm cache hit overhead (#215)."""

from __future__ import annotations

import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

STD_WORKLOADS = {
    "std_compress": 'import { gzipCompress } from "std:compress";\nconst data: uint8[] = [1, 2, 3, 4];\nconsole.log(gzipCompress(data).length);\n',
    "std_crypto_ed25519": 'import { ed25519PublicKey } from "std:crypto";\nconst seed: uint8[] = [1, 2, 3, 4];\nconsole.log(ed25519PublicKey(seed).length);\n',
    "std_crypto_argon2id": 'import { argon2id } from "std:crypto";\nconst empty: uint8[] = [];\nconsole.log(argon2id(empty, empty, empty, empty, 1, 8, 1, 32).length);\n',
    "std_crypto_aesgcm": 'import { aes256GcmSeal } from "std:crypto";\nconst empty: uint8[] = [];\nconsole.log(aes256GcmSeal(empty, empty, empty, empty).length);\n',
    "std_crypto_x25519": 'import { x25519PublicKey } from "std:crypto";\nconst k: uint8[] = [1, 2, 3, 4];\nconsole.log(x25519PublicKey(k).length);\n',
}

TIMING_RE = re.compile(r"\[eris codegen\] ir=(\d+)ms verify=(\d+)ms emit=(\d+)ms total=(\d+)ms")


def run_ms(cmd: list[str], env: dict[str, str]) -> tuple[float, str]:
    t0 = time.perf_counter()
    p = subprocess.run(cmd, env=env, text=True, capture_output=True)
    dt = (time.perf_counter() - t0) * 1000.0
    if p.returncode != 0:
        print(f"WARN: {' '.join(cmd)} failed ({p.returncode}): {p.stderr[:400]}", file=sys.stderr)
    return dt, p.stderr


def main() -> int:
    eris = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("ERIS", "eris")
    out_json = sys.argv[2] if len(sys.argv) > 2 else ""
    env = os.environ.copy()
    results: dict[str, object] = {"eris": eris, "workloads": {}}
    workloads: dict[str, object] = {}

    with tempfile.TemporaryDirectory(prefix="eris-cbench-") as td:
        td_path = Path(td)
        cache_dir = td_path / "cache"
        warm_env = {**env, "ERIS_BUILD_CACHE": str(cache_dir), "ERIS_TIMINGS": "1"}
        cold_env = {**env, "ERIS_NO_CACHE": "1", "ERIS_TIMINGS": "1"}

        hello = td_path / "hello.ers"
        hello.write_text('import { join } from "std:path";\nconsole.log(join("a", "b"));\n', encoding="utf-8")
        hello_bin = td_path / ("hello.exe" if os.name == "nt" else "hello")
        run_ms([eris, "build", str(hello), "--release", "-o", str(hello_bin)], warm_env)
        warm_samples = []
        for _ in range(7):
            dt, _ = run_ms([eris, "build", str(hello), "--release", "-o", str(hello_bin)], warm_env)
            warm_samples.append(dt)
        warm_med = round(statistics.median(warm_samples), 2)
        workloads["warm_release_hit_ms"] = warm_med
        print(f"warm_release_hit: median={warm_med:.2f}ms samples={[round(x, 1) for x in warm_samples]}")

        for name, code in STD_WORKLOADS.items():
            src = td_path / f"{name}.ers"
            src.write_text(code, encoding="utf-8")
            out_bin = td_path / f"{name}.out"
            dt, stderr = run_ms([eris, "build", str(src), "--release", "-o", str(out_bin)], cold_env)
            m = TIMING_RE.search(stderr)
            rec = {"total_ms": round(dt, 1)}
            if m:
                rec.update({"ir_ms": int(m.group(1)), "verify_ms": int(m.group(2)), "emit_ms": int(m.group(3))})
            workloads[name] = rec
            print(f"{name:22s} total={dt:7.1f}ms {rec}")

    results["workloads"] = workloads
    if out_json:
        Path(out_json).write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
