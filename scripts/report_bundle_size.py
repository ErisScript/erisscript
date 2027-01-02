#!/usr/bin/env python3
"""Report top size contributors inside a release tarball (.tar.gz) or zip (.zip)."""

from __future__ import annotations

import sys
import tarfile
import zipfile
from pathlib import Path


def format_bytes(n: int) -> str:
    for unit in ("B", "KB", "MB", "GB"):
        if n < 1024 or unit == "GB":
            return f"{n:.2f} {unit}" if unit != "B" else f"{n} B"
        n /= 1024
    return f"{n} B"


def list_entries(path: Path) -> list[tuple[str, int]]:
    if path.suffix == ".zip":
        with zipfile.ZipFile(path, "r") as zf:
            return [(i.filename, i.file_size) for i in zf.infolist() if not i.is_dir()]
    if path.name.endswith((".tar.gz", ".tgz")):
        with tarfile.open(path, "r:gz") as tf:
            return [(m.name, m.size) for m in tf.getmembers() if m.isfile()]
    return [(path.name, path.stat().st_size)]


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print("usage: report_bundle_size.py <archive-or-binary> [top_n]", file=sys.stderr)
        return 2
    target = Path(argv[1])
    top_n = int(argv[2]) if len(argv) >= 3 else 15
    entries = list_entries(target)
    entries.sort(key=lambda pair: pair[1], reverse=True)
    total_raw = sum(size for _, size in entries)
    print(f"File: {target.name} (archive={format_bytes(target.stat().st_size)}, raw={format_bytes(total_raw)}, files={len(entries)})")
    for name, size in entries[:top_n]:
        pct = (100.0 * size / total_raw) if total_raw else 0.0
        print(f"  {pct:5.1f}%  {format_bytes(size):>10}  {name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
