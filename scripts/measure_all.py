#!/usr/bin/env python3
"""Comprehensive ErisScript measurement harness (compiler size, binary sizes,
cold/warm compile times with ERIS_TIMINGS=1, broadened runtime benchmarks vs
C/Rust, and SIMD instruction verification)."""

import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CLASSIC = ["structs", "intloop", "sieve", "strings", "fib", "hello"]
BROAD = [
    "tests/cases/bce_loop_range.ers",
    "tests/cases/struct_op_overload.ers",
    "tests/cases/std_math.ers",
    "tests/cases/std_simd.ers",
    "tests/cases/std_compress.ers",
    "tests/cases/std_gc.ers",
    "tests/cases/std_crypto_x25519.ers",
    "tests/cases/std_crypto_aesgcm.ers",
    "tests/cases/std_crypto_ed25519.ers",
    "tests/cases/std_crypto_argon2id.ers",
]
TIMING_RE = re.compile(r"([a-z_]+)=(\d+)ms")


def file_size(p: Path) -> int:
    return p.stat().st_size if p.exists() else -1


def stripped_size(p: Path, tmp: Path) -> int:
    if not p.exists() or shutil.which("strip") is None:
        return -1
    copy = tmp / (p.name + ".stripped")
    shutil.copy2(p, copy)
    r = subprocess.run(["strip", str(copy)], capture_output=True)
    return copy.stat().st_size if r.returncode == 0 else -1


def parse_timings(stderr: str) -> dict:
    out = {}
    for line in stderr.splitlines():
        if "[eris timings]" in line or "[eris codegen]" in line:
            tag = "codegen" if "[eris codegen]" in line else "build"
            d = {}
            for k, v in TIMING_RE.findall(line):
                d[k] = int(v)
            if "(cached-bin)" in line:
                d["cached_bin"] = True
            out[tag] = d
            out[f"{tag}_raw"] = line.strip()
    return out


def simd_stats(bin_path: Path) -> dict:
    if not bin_path.exists() or shutil.which("objdump") is None:
        return {}
    r = subprocess.run(["objdump", "-d", str(bin_path)], capture_output=True, text=True)
    if r.returncode != 0:
        return {}
    pat = re.compile(r"\b(movaps|movups|addps|subps|mulps|divps|addpd|subpd|mulpd|divpd|fmadd\w*|paddd|pmulld|pxor|por|pand)\b")
    hits = {}
    for m in pat.finditer(r.stdout):
        op = m.group(1)
        hits[op] = hits.get(op, 0) + 1
    return {"total_simd_ops": sum(hits.values()), "top_ops": dict(sorted(hits.items(), key=lambda kv: -kv[1])[:8])}


def run_timed(cmd: list[str], warmup: int, runs: int) -> dict:
    for _ in range(warmup):
        subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    samples = []
    for _ in range(runs):
        t0 = time.perf_counter()
        subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        samples.append(time.perf_counter() - t0)
    return {
        "median_s": round(statistics.median(samples), 4),
        "stddev_s": round(statistics.pstdev(samples) if len(samples) > 1 else 0.0, 4),
        "min_s": round(min(samples), 4),
        "max_s": round(max(samples), 4),
        "runs": runs,
    }


def compile_and_measure(eris: str, src: Path, out: Path, release: bool, no_cache: bool) -> dict:
    env = os.environ.copy()
    env["ERIS_TIMINGS"] = "1"
    if no_cache:
        env["ERIS_NO_CACHE"] = "1"
    else:
        env.pop("ERIS_NO_CACHE", None)
    cmd = [eris, "build", str(src)]
    if release:
        cmd.append("--release")
    cmd += ["-o", str(out)]
    t0 = time.perf_counter()
    r = subprocess.run(cmd, env=env, capture_output=True, text=True)
    wall_ms = round((time.perf_counter() - t0) * 1000.0, 1)
    if r.returncode != 0:
        return {"ok": False, "wall_ms": wall_ms, "error": (r.stderr or r.stdout)[:400]}
    return {
        "ok": True,
        "wall_ms": wall_ms,
        "timings": parse_timings(r.stderr),
        "bytes": file_size(out),
    }


def main() -> int:
    eris = os.environ.get("ERIS", "./eris_stage2")
    out_json = Path(sys.argv[1] if len(sys.argv) > 1 else "dev-full-metrics.json")
    root = Path.cwd()
    report: dict = {"compiler": {}, "runtime_libs": {}, "classic": {}, "broad": {}, "baselines": {}}

    with tempfile.TemporaryDirectory(prefix="eris_measure_") as tmp_s:
        tmp = Path(tmp_s)
        ver = subprocess.run([eris, "--version"], capture_output=True, text=True).stdout.strip()
        report["compiler"]["version"] = ver
        for label, p in [
            ("eris_stage1", root / "eris_stage1"),
            ("eris_stage2", root / "eris_stage2"),
            ("bootstrap", root / ".bootstrap/erisscript-linux-x64/bin/eris"),
        ]:
            if p.exists():
                report["compiler"][label] = {
                    "unstripped_bytes": file_size(p),
                    "stripped_bytes": stripped_size(p, tmp),
                }
        for lib in [
            "selfhost/runtime/build/liberis_rt_self.a",
            "selfhost/runtime/wasm/build/liberis_rt_wasm.a",
            "selfhost/runtime/wasm/build/liberis_rt_wasm_component.a",
        ]:
            lp = root / lib
            if lp.exists():
                report["runtime_libs"][lp.name] = file_size(lp)

        # Classic benchmarks (cold + warm + debug/release sizes + runtime + C/Rust baselines)
        for name in CLASSIC:
            src = root / "bench" / f"{name}.ers"
            if not src.exists():
                continue
            out_rel = tmp / f"{name}_rel"
            out_dbg = tmp / f"{name}_dbg"
            cold_rel = compile_and_measure(eris, src, out_rel, release=True, no_cache=True)
            warm_rel_1 = compile_and_measure(eris, src, out_rel, release=True, no_cache=False)
            warm_rel_2 = compile_and_measure(eris, src, out_rel, release=True, no_cache=False)
            cold_dbg = compile_and_measure(eris, src, out_dbg, release=False, no_cache=True)
            entry = {
                "cold_release": cold_rel,
                "warm_release_prime": warm_rel_1,
                "warm_release_hit": warm_rel_2,
                "cold_debug": cold_dbg,
                "stripped_release_bytes": stripped_size(out_rel, tmp) if cold_rel.get("ok") else -1,
            }
            if cold_rel.get("ok"):
                args = ["40"] if name == "fib" else []
                runs = 7 if name == "structs" else 5
                entry["runtime"] = run_timed([str(out_rel)] + args, warmup=1, runs=runs)
                if name == "structs":
                    entry["simd"] = simd_stats(out_rel)
            report["classic"][name] = entry

            # C baseline
            c_src = root / "bench" / f"{name}.c"
            if c_src.exists() and shutil.which("gcc"):
                c_bin = tmp / f"{name}_c"
                if subprocess.run(["gcc", "-O3", str(c_src), "-o", str(c_bin)], capture_output=True).returncode == 0:
                    args = ["40"] if name == "fib" else []
                    runs = 7 if name == "structs" else 5
                    report["baselines"].setdefault("c_gcc_O3", {})[name] = run_timed([str(c_bin)] + args, warmup=1, runs=runs)
            # Rust baseline
            rs_src = root / "bench" / f"{name}.rs"
            if rs_src.exists() and shutil.which("rustc"):
                rs_bin = tmp / f"{name}_rs"
                if subprocess.run(["rustc", "-O", str(rs_src), "-o", str(rs_bin)], capture_output=True).returncode == 0:
                    args = ["40"] if name == "fib" else []
                    runs = 7 if name == "structs" else 5
                    report["baselines"].setdefault("rust_O", {})[name] = run_timed([str(rs_bin)] + args, warmup=1, runs=runs)

        # Broadened new feature & stdlib workloads
        for rel_src in BROAD:
            src = root / rel_src
            if not src.exists():
                continue
            name = src.stem
            out_rel = tmp / f"{name}_rel"
            cold_rel = compile_and_measure(eris, src, out_rel, release=True, no_cache=True)
            warm_rel_1 = compile_and_measure(eris, src, out_rel, release=True, no_cache=False)
            warm_rel_2 = compile_and_measure(eris, src, out_rel, release=True, no_cache=False)
            entry = {
                "cold_release": cold_rel,
                "warm_release_prime": warm_rel_1,
                "warm_release_hit": warm_rel_2,
                "stripped_release_bytes": stripped_size(out_rel, tmp) if cold_rel.get("ok") else -1,
            }
            if cold_rel.get("ok"):
                entry["runtime"] = run_timed([str(out_rel)], warmup=1, runs=5)
                if name == "std_simd":
                    entry["simd"] = simd_stats(out_rel)
            report["broad"][name] = entry

    out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
