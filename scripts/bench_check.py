#!/usr/bin/env python3
"""Continuous benchmark runner and regression detector for ErisScript (Issue #23).

Runs bench/*.ers with warmup + repeated samples, records median and stddev in JSON
(compatible with ErisScript.github.io historical tracking), and optionally compares
against a baseline JSON to flag regressions above --threshold (default 5%).
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run_bench(eris_bin: str, src: Path, out_bin: Path, runs: int, warmup: int) -> dict:
    subprocess.run(
        [eris_bin, "build", str(src), "--release", "-o", str(out_bin)],
        check=True,
    )
    for _ in range(warmup):
        subprocess.run([str(out_bin)], check=True, stdout=subprocess.DEVNULL)
    samples_ms = []
    for _ in range(runs):
        t0 = time.perf_counter()
        subprocess.run([str(out_bin)], check=True, stdout=subprocess.DEVNULL)
        samples_ms.append((time.perf_counter() - t0) * 1000.0)
    median_ms = statistics.median(samples_ms)
    stddev_ms = statistics.pstdev(samples_ms) if len(samples_ms) > 1 else 0.0
    return {
        "name": src.stem,
        "median_ms": round(median_ms, 3),
        "stddev_ms": round(stddev_ms, 3),
        "min_ms": round(min(samples_ms), 3),
        "max_ms": round(max(samples_ms), 3),
        "runs": runs,
    }


def compare_results(current: dict, baseline: dict, threshold_pct: float) -> list:
    base_map = {b["name"]: b["median_ms"] for b in baseline.get("benchmarks", [])}
    regressions = []
    for b in current["benchmarks"]:
        name = b["name"]
        if name not in base_map or base_map[name] <= 0.0:
            continue
        base_ms = base_map[name]
        cur_ms = b["median_ms"]
        delta_pct = ((cur_ms - base_ms) / base_ms) * 100.0
        b["baseline_ms"] = base_ms
        b["delta_pct"] = round(delta_pct, 2)
        if delta_pct >= threshold_pct:
            regressions.append((name, base_ms, cur_ms, delta_pct))
    return regressions


def main() -> int:
    ap = argparse.ArgumentParser(description="Run ErisScript benchmarks and check regressions.")
    ap.add_argument("--eris", default=os.environ.get("ERIS", "eris"), help="Path to eris binary")
    ap.add_argument("--bench-dir", default="bench", help="Benchmark source directory")
    ap.add_argument("--runs", type=int, default=5, help="Timed runs per benchmark")
    ap.add_argument("--warmup", type=int, default=1, help="Warmup runs per benchmark")
    ap.add_argument("--out", default="", help="Write JSON results to this file")
    ap.add_argument("--baseline", default="", help="Baseline JSON file for regression check")
    ap.add_argument("--threshold", type=float, default=5.0, help="Regression threshold percent")
    args = ap.parse_args()

    bench_dir = Path(args.bench_dir)
    sources = sorted(p for p in bench_dir.glob("*.ers") if p.is_file())
    if not sources:
        print(f"error: no benchmark .ers files found in {bench_dir}", file=sys.stderr)
        return 1

    results = []
    with tempfile.TemporaryDirectory(prefix="eris_bench_") as tmp:
        tmp_dir = Path(tmp)
        for src in sources:
            ext = ".exe" if os.name == "nt" else ""
            out_bin = tmp_dir / f"{src.stem}{ext}"
            rec = run_bench(args.eris, src, out_bin, args.runs, args.warmup)
            results.append(rec)
            print(f"{rec['name']:12s} median={rec['median_ms']:8.3f}ms stddev={rec['stddev_ms']:7.3f}ms")

    payload = {
        "schema": 1,
        "platform": sys.platform,
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "benchmarks": results,
    }

    regressions = []
    if args.baseline:
        base_path = Path(args.baseline)
        if base_path.exists():
            baseline = json.loads(base_path.read_text(encoding="utf-8"))
            regressions = compare_results(payload, baseline, args.threshold)
            for name, base_ms, cur_ms, delta in regressions:
                print(
                    f"REGRESSION {name}: baseline={base_ms:.3f}ms current={cur_ms:.3f}ms (+{delta:.2f}% >= {args.threshold:.1f}%)",
                    file=sys.stderr,
                )

    if args.out:
        out_path = Path(args.out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    return 1 if regressions else 0


if __name__ == "__main__":
    raise SystemExit(main())
