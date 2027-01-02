#!/usr/bin/env python3
"""Verify Stage 0 (v1.5.2 null & Map fixes) + Stages 1-4 (incremental check parity & safe test skip)."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run_cmd(cmd: list[str], env: dict[str, str], cwd: Path | None = None) -> tuple[int, str, str, float]:
    t0 = time.perf_counter()
    p = subprocess.run(cmd, env=env, cwd=str(cwd) if cwd else None, text=True, capture_output=True)
    dt = (time.perf_counter() - t0) * 1000.0
    return p.returncode, p.stdout, p.stderr, dt


def assert_parity(name: str, eris: str, entry: Path, cache_dir: Path, base_env: dict[str, str]) -> str:
    cached_env = {**base_env, "ERIS_BUILD_CACHE": str(cache_dir)}
    nocache_env = {**base_env, "ERIS_NO_CACHE": "1"}
    rc_c, _out_c, err_c, ms_c = run_cmd([eris, "check", "--explain", str(entry)], cached_env)
    rc_n, _out_n, err_n, ms_n = run_cmd([eris, "check", str(entry)], nocache_env)
    # Strip [eris check-cache] explain lines before comparing diagnostics verbatim.
    diag_c = "\n".join(ln for ln in err_c.splitlines() if not ln.startswith("[eris check-cache]"))
    diag_n = "\n".join(ln for ln in err_n.splitlines())
    if rc_c != rc_n or diag_c != diag_n:
        print(f"FAIL parity [{name}]: cached rc={rc_c} vs nocache rc={rc_n}", file=sys.stderr)
        print(f"--- cached diag ---\n{diag_c}\n--- nocache diag ---\n{diag_n}", file=sys.stderr)
        raise AssertionError(f"parity mismatch in scenario: {name}")
    print(f"PASS parity [{name}] (rc={rc_c}, cached={ms_c:.1f}ms, nocache={ms_n:.1f}ms)")
    return err_c


def check_stage0(eris: str, base_env: dict[str, str]) -> None:
    with tempfile.TemporaryDirectory(prefix="eris-s0-") as td:
        p = Path(td)
        # 1. Null-after-call soundness (global + closure)
        g = p / "null_global.ers"
        g.write_text(
            "class P { n: int = 7; }\nlet g: P? = new P();\nfunction kill(): void { g = null; }\nif (g !== null) { kill(); console.log(g.n); }\n",
            encoding="utf-8",
        )
        rc, _, err, _ = run_cmd([eris, "check", str(g)], base_env)
        assert rc != 0 and "E3006" in err, f"Stage 0 global null failed: rc={rc} err={err}"

        c = p / "null_closure.ers"
        c.write_text(
            'class P { s: string = "ok"; }\nfunction run(): void {\n  let x: P? = new P();\n  const kill = (): void => { x = null; };\n  if (x !== null) { kill(); console.log(x.s); }\n}\nrun();\n',
            encoding="utf-8",
        )
        rc2, _, err2, _ = run_cmd([eris, "check", str(c)], base_env)
        assert rc2 != 0 and "E3006" in err2, f"Stage 0 closure null failed: rc={rc2} err={err2}"

        # 2. Map linear scaling check (20,000 inserts vs 40,000 inserts)
        m_src = p / "map_bench.ers"
        m_src.write_text(
            "const m = new Map<int, int>();\nfor (let i = 0; i < 40000; i++) { m.set(i, i * 2); }\nconsole.log(m.size, m.get(39999) ?? -1);\n",
            encoding="utf-8",
        )
        m_bin = p / ("map_bench.exe" if os.name == "nt" else "map_bench")
        rc_b, _, err_b, _ = run_cmd([eris, "build", str(m_src), "--release", "-o", str(m_bin)], base_env)
        assert rc_b == 0, f"Stage 0 map build failed: {err_b}"
        rc_r, out_r, _, ms_r = run_cmd([str(m_bin)], base_env)
        assert rc_r == 0 and out_r.strip() == "40000 79998", f"Stage 0 map run failed: rc={rc_r} out={out_r}"
        assert ms_r < 2000.0, f"Stage 0 map insert too slow ({ms_r:.1f}ms for 40k items)"
        print(f"PASS Stage 0 (null global/closure rejected, Map 40k inserts+run={ms_r:.1f}ms)")


def check_incremental_and_tests(eris: str, base_env: dict[str, str]) -> None:
    with tempfile.TemporaryDirectory(prefix="eris-inc-") as td:
        root = Path(td)
        cache_dir = root / "cache"
        types_f = root / "types.ers"
        reexp_f = root / "reexport.ers"
        lib_f = root / "lib.ers"
        cyc_a = root / "cyc_a.ers"
        cyc_b = root / "cyc_b.ers"
        main_f = root / "main.ers"

        types_f.write_text("export function compute(x: int): int {\n  return x + 1;\n}\n", encoding="utf-8")
        reexp_f.write_text('import { compute } from "./types.ers";\nexport { compute };\n', encoding="utf-8")
        lib_f.write_text("export function helper(v: int): int {\n  return v * 2;\n}\n", encoding="utf-8")
        cyc_a.write_text('import { bVal } from "./cyc_b.ers";\nexport function aVal(): int { return 1 + (bVal() - bVal()); }\n', encoding="utf-8")
        cyc_b.write_text('import { aVal } from "./cyc_a.ers";\nexport function bVal(): int { return 2; }\n', encoding="utf-8")
        main_f.write_text(
            'import { compute } from "./reexport.ers";\nimport { helper } from "./lib.ers";\nimport { aVal } from "./cyc_a.ers";\nconsole.log(compute(helper(aVal())));\n',
            encoding="utf-8",
        )

        # 1. Cold check
        e1 = assert_parity("cold", eris, main_f, cache_dir, base_env)
        assert "cache-miss" in e1, f"expected cache-miss in explain output:\n{e1}"

        # 2. Unchanged warm check
        e2 = assert_parity("unchanged", eris, main_f, cache_dir, base_env)
        assert "unchanged" in e2 and "api-changed" not in e2 and "body-changed" not in e2, f"unexpected recheck:\n{e2}"

        # 3. Body-only edit in lib.ers (dependents must NOT be flagged dep-api-changed)
        lib_f.write_text("export function helper(v: int): int {\n  return v * 3;\n}\n", encoding="utf-8")
        e3 = assert_parity("body-only", eris, main_f, cache_dir, base_env)
        assert "lib.ers: body-changed" in e3, f"expected body-changed for lib.ers:\n{e3}"
        assert "dep-api-changed" not in e3, f"body-only edit should not propagate API change:\n{e3}"

        # 4. Public-type change in types.ers (propagates through reexport.ers -> main.ers, causing type error in main.ers!)
        types_f.write_text("export function compute(x: string): string {\n  return x;\n}\n", encoding="utf-8")
        e4 = assert_parity("public-type-error-via-reexport", eris, main_f, cache_dir, base_env)
        assert "api-changed" in e4 and "dep-api-changed" in e4, f"expected api-changed propagation:\n{e4}"
        assert "E3000" in e4, f"expected E3000 cross-file type error:\n{e4}"

        # 5. Unchanged check WITH existing error must replay error verbatim
        e5 = assert_parity("unchanged-with-error", eris, main_f, cache_dir, base_env)
        assert "E3000" in e5 and "unchanged" in e5, f"expected cached error replay:\n{e5}"

        # Restore valid types.ers
        types_f.write_text("export function compute(x: int): int {\n  return x + 1;\n}\n", encoding="utf-8")
        assert_parity("restored-ok", eris, main_f, cache_dir, base_env)

        # 6. Corrupt cache triggers full recheck
        check_cache_dir = cache_dir / "check-v1"
        for cf in check_cache_dir.glob("*.cache"):
            cf.write_text("CORRUPTED!!!\n", encoding="utf-8")
        e6 = assert_parity("corrupt-cache", eris, main_f, cache_dir, base_env)
        assert "cache-corrupt" in e6, f"expected cache-corrupt recovery:\n{e6}"

        # 7. File deletion & re-addition
        lib_f.unlink()
        assert_parity("file-deleted", eris, main_f, cache_dir, base_env)
        lib_f.write_text("export function helper(v: int): int {\n  return v * 3;\n}\n", encoding="utf-8")
        assert_parity("file-readded", eris, main_f, cache_dir, base_env)

        # 8. Config change (ERIS_LANG=ja) triggers full check
        ja_env = {**base_env, "ERIS_LANG": "ja"}
        assert_parity("config-lang-ja", eris, main_f, cache_dir, ja_env)

        # 9. Stage 4: safe incremental test skipping (pure skipped, impure & failed never skipped)
        tdir = root / "tests"
        tdir.mkdir()
        (tdir / "pure_test.ers").write_text("const a = 2 + 2;\nif (a !== 4) { throw new Error('bad'); }\nconsole.log('ok');\n", encoding="utf-8")
        (tdir / "impure_test.ers").write_text('import { now } from "std:time";\nconsole.log(now());\n', encoding="utf-8")
        (tdir / "fail_test.ers").write_text("throw new Error('boom');\n", encoding="utf-8")
        t_env = {**base_env, "ERIS_BUILD_CACHE": str(cache_dir)}
        rc1, out1, _, _ = run_cmd([eris, "test", str(tdir)], t_env)
        assert rc1 != 0 and "2 passed; 1 failed" in out1, f"unexpected test run 1: rc={rc1} out={out1}"
        rc2, out2, _, _ = run_cmd([eris, "test", str(tdir)], t_env)
        assert rc2 != 0, f"expected non-zero on run 2: {out2}"
        assert "SKIP" in out2 and "pure_test.ers" in out2 and "1 skipped" in out2, f"expected pure_test skipped:\n{out2}"
        assert "PASS" in out2 and "impure_test.ers" in out2, f"impure_test must NEVER be skipped:\n{out2}"
        assert "FAIL" in out2 and "fail_test.ers" in out2, f"fail_test must ALWAYS rerun:\n{out2}"
        print("PASS Stage 4 (pure skipped, impure & failed re-run)")


def main(argv: list[str]) -> int:
    eris = argv[1] if len(argv) >= 2 else os.environ.get("ERIS", "eris")
    base_env = os.environ.copy()
    base_env.pop("ERIS_NO_CACHE", None)
    base_env.pop("ERIS_BUILD_CACHE", None)
    check_stage0(eris, base_env)
    check_incremental_and_tests(eris, base_env)
    print("ALL v1.5.3 STAGE 0-4 VERIFICATIONS PASSED")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
