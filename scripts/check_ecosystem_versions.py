#!/usr/bin/env python3
"""Verify that ErisScript org packages match across main/eris.toml, latest tag, and eris-registry."""

from __future__ import annotations

import json
import re
import sys
import urllib.request

PACKAGES = ["eris-wgpu", "wgpui-kit", "eriten", "eris-phaser"]


def fetch_text(url: str) -> str:
    req = urllib.request.Request(url, headers={"User-Agent": "eris-version-check"})
    with urllib.request.urlopen(req, timeout=15) as resp:
        return resp.read().decode("utf-8")


def main() -> int:
    mismatches = 0
    for name in PACKAGES:
        toml = fetch_text(f"https://raw.githubusercontent.com/ErisScript/{name}/main/eris.toml")
        m = re.search(r'^version\s*=\s*"([^"]+)"', toml, re.MULTILINE)
        toml_ver = m.group(1) if m else "?"

        tags = json.loads(fetch_text(f"https://api.github.com/repos/ErisScript/{name}/tags?per_page=1"))
        tag_ver = tags[0]["name"].lstrip("v") if tags else "?"

        reg = json.loads(fetch_text(f"https://raw.githubusercontent.com/ErisScript/eris-registry/main/packages/{name[0]}/{name}.json"))
        reg_ver = reg.get("latest", "?")

        ok = toml_ver == tag_ver == reg_ver and toml_ver != "?"
        status = "OK" if ok else "MISMATCH"
        print(f"{status:8} {name:12} eris.toml={toml_ver}  tag=v{tag_ver}  registry={reg_ver}")
        if not ok:
            mismatches += 1
    return 1 if mismatches else 0


if __name__ == "__main__":
    raise SystemExit(main())
