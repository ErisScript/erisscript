#!/usr/bin/env python3
"""Compare exported std:* symbols between two git refs to catch accidental breaking removals."""

from __future__ import annotations

import re
import subprocess
import sys

EXPORT_RE = re.compile(
    r"^export\s+(?:async\s+)?(?:function|class|struct|interface|type|enum|const|let)\s+([A-Za-z_][A-Za-z0-9_]*)",
    re.MULTILINE,
)


def list_std_files(ref: str) -> list[str]:
    out = subprocess.check_output(
        ["git", "ls-tree", "--name-only", ref, "std/"],
        text=True,
    )
    return sorted(line.strip() for line in out.splitlines() if line.strip().endswith(".ers"))


def exports_at(ref: str) -> dict[str, set[str]]:
    result: dict[str, set[str]] = {}
    for path in list_std_files(ref):
        src = subprocess.check_output(["git", "show", f"{ref}:{path}"], text=True, encoding="utf-8", errors="replace")
        result[path] = set(EXPORT_RE.findall(src))
    return result


def main(argv: list[str]) -> int:
    base_ref = argv[1] if len(argv) >= 2 else "v1.5.0"
    head_ref = argv[2] if len(argv) >= 3 else "HEAD"
    base = exports_at(base_ref)
    head = exports_at(head_ref)

    removed_total = 0
    added_total = 0
    for path in sorted(set(base) | set(head)):
        b = base.get(path, set())
        h = head.get(path, set())
        removed = sorted(b - h)
        added = sorted(h - b)
        if removed:
            print(f"REMOVED {path}: {', '.join(removed)}")
            removed_total += len(removed)
        if added:
            print(f"ADDED   {path}: {', '.join(added)}")
            added_total += len(added)

    print(f"std API diff ({base_ref}..{head_ref}): +{added_total} added, -{removed_total} removed")
    return 1 if removed_total else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
