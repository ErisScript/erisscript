#!/usr/bin/env python3
"""Package bundler, SHA-256 digest, registry metadata generator, and signature verifier.

Supports Roadmap #46 / Issue #49 (`eris publish` + `--verify-sig`):
- `pack`: creates a deterministic `.tar.gz` from a package directory containing `eris.toml`,
  computes SHA-256, and emits registry JSON metadata (`name`, `version`, `tarball`, `sha256`, `eris`).
- `verify`: verifies a tarball's SHA-256 digest (and optional HMAC-SHA256 `.sig` file)
  and exits non-zero on any mismatch.
"""

import argparse
import hashlib
import hmac
import json
import os
import sys
import tarfile
from pathlib import Path

try:
    import tomllib
except ImportError:  # pragma: no cover
    tomllib = None


def parse_manifest(path: Path) -> dict:
    raw = path.read_text(encoding="utf-8")
    if tomllib is not None:
        return tomllib.loads(raw)
    pkg = {}
    in_pkg = False
    for line in raw.splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        if s.startswith("[") and s.endswith("]"):
            in_pkg = s[1:-1].strip() == "package"
            continue
        if in_pkg and "=" in s:
            k, v = s.split("=", 1)
            pkg[k.strip()] = v.strip().strip('"').strip("'")
    return {"package": pkg}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def compute_hmac_sig(tarball: Path, secret: str) -> str:
    mac = hmac.new(secret.encode("utf-8"), digestmod=hashlib.sha256)
    with tarball.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            mac.update(chunk)
    return mac.hexdigest()


def build_tarball(pkg_dir: Path, out_tgz: Path, root_name: str) -> None:
    files = sorted(
        p for p in pkg_dir.rglob("*")
        if p.is_file() and not any(part.startswith(".") or part == "target" for part in p.relative_to(pkg_dir).parts)
    )
    out_tgz.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(out_tgz, "w:gz") as tf:
        for f in files:
            rel = f.relative_to(pkg_dir).as_posix()
            info = tf.gettarinfo(str(f), arcname=f"{root_name}/{rel}")
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            info.mtime = 0
            with f.open("rb") as fh:
                tf.addfile(info, fh)


def cmd_pack(args: argparse.Namespace) -> int:
    pkg_dir = Path(args.dir).resolve()
    manifest_path = pkg_dir / "eris.toml"
    if not manifest_path.is_file():
        print(f"error: eris.toml not found in {pkg_dir}", file=sys.stderr)
        return 1
    manifest = parse_manifest(manifest_path)
    pkg = manifest.get("package", {})
    name = pkg.get("name", "")
    version = pkg.get("version", "")
    eris_ver = pkg.get("eris", "")
    if not name or not version:
        print("error: eris.toml [package] must define name and version", file=sys.stderr)
        return 1

    out_dir = Path(args.out_dir).resolve()
    tgz_name = f"{name}-{version}.tar.gz"
    tgz_path = out_dir / tgz_name
    build_tarball(pkg_dir, tgz_path, f"{name}-{version}")
    digest = sha256_file(tgz_path)

    meta = {
        "name": name,
        "version": version,
        "eris": eris_ver,
        "tarball": args.base_url.rstrip("/") + "/" + tgz_name if args.base_url else tgz_name,
        "sha256": digest,
    }
    meta_path = out_dir / f"{name}-{version}.json"
    meta_path.write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")

    if args.sign_key:
        sig_path = out_dir / f"{tgz_name}.sig"
        sig_path.write_text(compute_hmac_sig(tgz_path, args.sign_key) + "\n", encoding="utf-8")
        print(f"signed: {sig_path}")

    print(f"packed: {tgz_path}")
    print(f"sha256: {digest}")
    print(f"meta:   {meta_path}")
    return 0


def cmd_verify(args: argparse.Namespace) -> int:
    tgz_path = Path(args.tarball)
    if not tgz_path.is_file():
        print(f"error: tarball not found: {tgz_path}", file=sys.stderr)
        return 1
    actual = sha256_file(tgz_path)
    if args.sha256 and not hmac.compare_digest(actual.lower(), args.sha256.lower()):
        print(f"error: sha256 mismatch: expected {args.sha256}, got {actual}", file=sys.stderr)
        return 1
    if args.verify_sig:
        sig_file = Path(args.sig) if args.sig else Path(str(tgz_path) + ".sig")
        if not sig_file.is_file():
            print(f"error: signature file not found: {sig_file}", file=sys.stderr)
            return 1
        if not args.sign_key:
            print("error: --sign-key required with --verify-sig", file=sys.stderr)
            return 1
        expected_sig = sig_file.read_text(encoding="utf-8").strip().lower()
        actual_sig = compute_hmac_sig(tgz_path, args.sign_key).lower()
        if not hmac.compare_digest(actual_sig, expected_sig):
            print("error: signature verification failed", file=sys.stderr)
            return 1
    print(f"verified: {tgz_path} (sha256={actual})")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description="ErisScript package publisher & verifier")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_pack = sub.add_parser("pack", help="Pack a package directory and generate registry metadata")
    p_pack.add_argument("dir", nargs="?", default=".")
    p_pack.add_argument("--out-dir", default="dist")
    p_pack.add_argument("--base-url", default="")
    p_pack.add_argument("--sign-key", default=os.environ.get("ERIS_SIGN_KEY", ""))

    p_ver = sub.add_parser("verify", help="Verify package tarball sha256 and optional signature")
    p_ver.add_argument("tarball")
    p_ver.add_argument("--sha256", default="")
    p_ver.add_argument("--verify-sig", action="store_true")
    p_ver.add_argument("--sig", default="")
    p_ver.add_argument("--sign-key", default=os.environ.get("ERIS_SIGN_KEY", ""))

    args = ap.parse_args()
    if args.cmd == "pack":
        return cmd_pack(args)
    return cmd_verify(args)


if __name__ == "__main__":
    raise SystemExit(main())
