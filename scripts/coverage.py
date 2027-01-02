#!/usr/bin/env python3
"""Summarize LCOV coverage reports and optionally enforce a minimum line ratio.

Usage:
  python scripts/coverage.py summary <lcov.info> [--min-pct <float>] [--json <out.json>]
  python scripts/coverage.py self-test
"""

from __future__ import annotations

import argparse
import json
import sys
import tempfile
from pathlib import Path


def parse_lcov(path: Path) -> dict[str, object]:
    files: list[dict[str, object]] = []
    cur_file = ""
    lf = 0
    lh = 0
    total_lf = 0
    total_lh = 0

    for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw.strip()
        if line.startswith("SF:"):
            cur_file = line[3:]
            lf = 0
            lh = 0
        elif line.startswith("DA:"):
            parts = line[3:].split(",")
            if len(parts) >= 2:
                try:
                    hits = int(parts[1])
                except ValueError:
                    hits = 0
                lf += 1
                if hits > 0:
                    lh += 1
        elif line == "end_of_record":
            if cur_file:
                pct = (lh * 100.0 / lf) if lf > 0 else 100.0
                files.append({
                    "file": cur_file,
                    "lines_found": lf,
                    "lines_hit": lh,
                    "pct": round(pct, 2),
                })
                total_lf += lf
                total_lh += lh
            cur_file = ""
            lf = 0
            lh = 0

    total_pct = (total_lh * 100.0 / total_lf) if total_lf > 0 else 0.0
    return {
        "files": files,
        "lines_found": total_lf,
        "lines_hit": total_lh,
        "pct": round(total_pct, 2),
    }


def cmd_summary(args: argparse.Namespace) -> int:
    data = parse_lcov(Path(args.lcov))
    pct = float(data["pct"])
    print(f"Coverage: {data['lines_hit']}/{data['lines_found']} lines ({pct:.2f}%)")
    if args.json:
        Path(args.json).write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    if args.min_pct is not None and pct < args.min_pct:
        print(f"ERROR: coverage {pct:.2f}% is below threshold {args.min_pct:.2f}%", file=sys.stderr)
        return 1
    return 0


def cmd_self_test(_: argparse.Namespace) -> int:
    sample = (
        "TN:\n"
        "SF:selfhost/runtime/rt_abi.c\n"
        "DA:1,3\n"
        "DA:2,0\n"
        "DA:3,1\n"
        "DA:4,1\n"
        "end_of_record\n"
    )
    with tempfile.TemporaryDirectory() as td:
        p = Path(td) / "test.info"
        p.write_text(sample, encoding="utf-8")
        res = parse_lcov(p)
        assert res["lines_found"] == 4, res
        assert res["lines_hit"] == 3, res
        assert res["pct"] == 75.0, res
    print("coverage.py self-test OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="LCOV coverage helper for ErisScript")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_sum = sub.add_parser("summary", help="Print LCOV summary and check optional threshold")
    p_sum.add_argument("lcov", help="Path to lcov.info")
    p_sum.add_argument("--min-pct", type=float, default=None, help="Fail if total line coverage is below this percent")
    p_sum.add_argument("--json", default=None, help="Optional path to write JSON summary")
    p_sum.set_defaults(func=cmd_summary)

    p_test = sub.add_parser("self-test", help="Run built-in parser self-test")
    p_test.set_defaults(func=cmd_self_test)

    args = parser.parse_args()
    return int(args.func(args))


if __name__ == "__main__":
    raise SystemExit(main())
