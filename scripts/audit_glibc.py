#!/usr/bin/env python3
"""Audit ELF binaries/shared libraries inside a directory or tarball for GLIBC version requirements."""

from __future__ import annotations

import re
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

GLIBC_RE = re.compile(r"GLIBC_(\d+)\.(\d+)(?:\.(\d+))?")


def ver_tuple(s: str) -> tuple[int, int, int]:
    parts = [int(x) for x in s.split(".")]
    while len(parts) < 3:
        parts.append(0)
    return (parts[0], parts[1], parts[2])


def is_elf(path: Path) -> bool:
    try:
        with open(path, "rb") as fp:
            return fp.read(4) == b"\x7fELF"
    except OSError:
        return False


def scan_dir(root: Path, ceiling: tuple[int, int, int]) -> int:
    above = 0
    rows: list[tuple[tuple[int, int, int], str]] = []
    for p in sorted(root.rglob("*")):
        if not p.is_file() or p.is_symlink() or not is_elf(p):
            continue
        out = subprocess.check_output(["readelf", "-V", str(p)], text=True, stderr=subprocess.DEVNULL)
        vers = {ver_tuple(".".join(g for g in m.groups() if g is not None)) for m in GLIBC_RE.finditer(out)}
        if not vers:
            continue
        mx = max(vers)
        rel = str(p.relative_to(root))
        rows.append((mx, rel))
        if mx > ceiling:
            above += 1
    rows.sort(reverse=True)
    ceil_str = ".".join(str(x) for x in ceiling[:2])
    print(f"GLIBC audit (ceiling={ceil_str}, elf_count={len(rows)}, above_ceiling={above}):")
    for mx, rel in rows:
        flag = "ABOVE" if mx > ceiling else "OK   "
        ver_str = f"{mx[0]}.{mx[1]}" if mx[2] == 0 else f"{mx[0]}.{mx[1]}.{mx[2]}"
        print(f"  {flag}  GLIBC_{ver_str:<6}  {rel}")
    return 1 if above else 0


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print("usage: audit_glibc.py <dir-or-tar.gz> [ceiling, default 2.35]", file=sys.stderr)
        return 2
    target = Path(argv[1])
    ceiling = ver_tuple(argv[2] if len(argv) >= 3 else "2.35")
    if target.is_dir():
        return scan_dir(target, ceiling)
    with tempfile.TemporaryDirectory(prefix="eris-glibc-") as td:
        with tarfile.open(target, "r:*") as tf:
            tf.extractall(td)
        return scan_dir(Path(td), ceiling)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
