#!/usr/bin/env python3
"""Minimal stdio integration smoke test for `eris lsp` and `eris dap` (#218)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path


def frame(msg: dict[str, object]) -> bytes:
    body = json.dumps(msg).encode("utf-8")
    return f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body


def read_msg(stream) -> dict[str, object]:
    headers: dict[str, str] = {}
    while True:
        line = stream.readline()
        if not line:
            raise RuntimeError("unexpected EOF reading headers")
        text = line.decode("ascii").strip()
        if not text:
            break
        k, v = text.split(":", 1)
        headers[k.strip().lower()] = v.strip()
    n = int(headers["content-length"])
    raw = stream.read(n)
    if len(raw) != n:
        raise RuntimeError(f"truncated body: got {len(raw)}, expected {n}")
    return json.loads(raw.decode("utf-8"))


def test_lsp(eris: str) -> None:
    with tempfile.TemporaryDirectory(prefix="eris-lsp-") as td:
        sample = Path(td) / "main.ers"
        sample.write_text("function add(a: int, b: int): int {\n  return a + b;\n}\nconsole.log(add(1, 2));\n", encoding="utf-8")
        uri = sample.as_uri()
        proc = subprocess.Popen([eris, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        assert proc.stdin and proc.stdout
        try:
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}))
            proc.stdin.flush()
            init_resp = read_msg(proc.stdout)
            assert init_resp.get("id") == 1 and "result" in init_resp, f"bad init: {init_resp}"

            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
                "textDocument": {"uri": uri, "languageId": "erisscript", "version": 1, "text": sample.read_text(encoding="utf-8")}
            }}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 2, "method": "textDocument/hover", "params": {
                "textDocument": {"uri": uri}, "position": {"line": 0, "character": 10}
            }}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": None}))
            proc.stdin.flush()

            seen_ids: set[int] = set()
            for _ in range(10):
                msg = read_msg(proc.stdout)
                if "id" in msg and isinstance(msg["id"], int):
                    seen_ids.add(msg["id"])
                    if {2, 3}.issubset(seen_ids):
                        break
            assert {2, 3}.issubset(seen_ids), f"missing responses: {seen_ids}"
            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "exit", "params": None}))
            proc.stdin.flush()
        finally:
            proc.stdin.close()
            rc = proc.wait(timeout=10)
            assert rc == 0, f"lsp exited {rc}"
    print("PASS eris lsp smoke")


def test_dap(eris: str) -> None:
    proc = subprocess.Popen([eris, "dap"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    assert proc.stdin and proc.stdout
    try:
        proc.stdin.write(frame({"seq": 1, "type": "request", "command": "initialize", "arguments": {"adapterID": "eris"}}))
        proc.stdin.flush()
        resp = read_msg(proc.stdout)
        assert resp.get("type") == "response" and resp.get("command") == "initialize" and resp.get("success") is True, f"bad dap init: {resp}"
        proc.stdin.write(frame({"seq": 2, "type": "request", "command": "disconnect", "arguments": {}}))
        proc.stdin.flush()
        resp2: dict[str, object] = {}
        for _ in range(5):
            msg = read_msg(proc.stdout)
            if msg.get("type") == "response":
                resp2 = msg
                break
        assert resp2.get("command") == "disconnect", f"bad dap disconnect: {resp2}"
    finally:
        proc.stdin.close()
        rc = proc.wait(timeout=10)
        assert rc == 0, f"dap exited {rc}"
    print("PASS eris dap smoke")


def main(argv: list[str]) -> int:
    eris = argv[1] if len(argv) >= 2 else os.environ.get("ERIS", "eris")
    test_lsp(eris)
    test_dap(eris)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
