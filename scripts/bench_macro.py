#!/usr/bin/env python3
"""Macrobenchmark runner for ErisScript (#220): GC pacing, JSON pipeline, HTTP latency percentiles."""

from __future__ import annotations

import json
import math
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def percentile(values: list[float], pct: float) -> float:
    if not values:
        return 0.0
    s = sorted(values)
    idx = min(len(s) - 1, max(0, math.ceil((pct / 100.0) * len(s)) - 1))
    return round(s[idx], 4)


def run_binary(bin_path: Path, runs: int) -> dict[str, object]:
    # 1 warmup
    subprocess.run([str(bin_path)], capture_output=True, check=True)
    times: list[float] = []
    last_out = ""
    for _ in range(runs):
        t0 = time.perf_counter()
        proc = subprocess.run([str(bin_path)], capture_output=True, text=True, check=True)
        times.append(time.perf_counter() - t0)
        last_out = proc.stdout.strip()
    return {
        "runs": runs,
        "median_s": round(statistics.median(times), 4),
        "p95_s": percentile(times, 95),
        "p99_s": percentile(times, 99),
        "min_s": round(min(times), 4),
        "max_s": round(max(times), 4),
        "stdout": last_out,
    }


def main(argv: list[str]) -> int:
    eris = argv[1] if len(argv) >= 2 else os.environ.get("ERIS", "eris")
    runs = int(argv[2]) if len(argv) >= 3 else 5
    root = Path(__file__).resolve().parent.parent
    targets = [
        root / "bench" / "macro" / "gc_frame_pacing.ers",
        root / "bench" / "macro" / "json_pipeline.ers",
    ]
    report: dict[str, object] = {"eris": eris, "workloads": {}}
    with tempfile.TemporaryDirectory(prefix="eris-macro-") as td:
        for src in targets:
            name = src.stem
            out_bin = Path(td) / name
            t0 = time.perf_counter()
            subprocess.run([eris, "build", str(src), "--release", "-o", str(out_bin)], check=True)
            compile_s = round(time.perf_counter() - t0, 3)
            stats = run_binary(out_bin, runs)
            stats["compile_s"] = compile_s
            stats["stripped_bytes"] = out_bin.stat().st_size
            report["workloads"][name] = stats
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
