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
        helper = Path(td) / "helper.ers"
        helper_src = "export function add(a: int, b: int): int {\n  return a + b;\n}\n"
        helper.write_text(helper_src, encoding="utf-8")
        helper_uri = helper.as_uri()

        sample = Path(td) / "main.ers"
        sample_src = 'import { add } from "./helper.ers";\nconsole.log(add(1, 2));\n'
        sample.write_text(sample_src, encoding="utf-8")
        uri = sample.as_uri()

        bad = Path(td) / "bad.ers"
        bad_src = "function len(s: string?): int {\n  return s.length;\n}\n"
        bad.write_text(bad_src, encoding="utf-8")
        bad_uri = bad.as_uri()

        proc = subprocess.Popen([eris, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        assert proc.stdin and proc.stdout
        try:
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}))
            proc.stdin.flush()
            init_resp = read_msg(proc.stdout)
            assert init_resp.get("id") == 1 and "result" in init_resp, f"bad init: {init_resp}"

            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
                "textDocument": {"uri": helper_uri, "languageId": "erisscript", "version": 1, "text": helper_src}
            }}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
                "textDocument": {"uri": uri, "languageId": "erisscript", "version": 1, "text": sample_src}
            }}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
                "textDocument": {"uri": bad_uri, "languageId": "erisscript", "version": 1, "text": bad_src}
            }}))
            # Cross-file hover on `add` in main.ers (line 1, col 13)
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 2, "method": "textDocument/hover", "params": {
                "textDocument": {"uri": uri}, "position": {"line": 1, "character": 13}
            }}))
            # Cross-file go-to-definition on `add` -> helper.ers:0:16
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 3, "method": "textDocument/definition", "params": {
                "textDocument": {"uri": uri}, "position": {"line": 1, "character": 13}
            }}))
            # Cross-file references on `add` across main.ers + helper.ers
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 4, "method": "textDocument/references", "params": {
                "textDocument": {"uri": uri}, "position": {"line": 1, "character": 13},
                "context": {"includeDeclaration": True},
            }}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 5, "method": "textDocument/completion", "params": {
                "textDocument": {"uri": uri}, "position": {"line": 1, "character": 1}
            }}))
            proc.stdin.write(frame({"jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": None}))
            proc.stdin.flush()

            responses: dict[int, dict[str, object]] = {}
            bad_diags: list[object] = []
            for _ in range(25):
                msg = read_msg(proc.stdout)
                if msg.get("method") == "textDocument/publishDiagnostics":
                    params = msg.get("params") or {}
                    if isinstance(params, dict) and params.get("uri") == bad_uri:
                        diags = params.get("diagnostics") or []
                        if isinstance(diags, list):
                            bad_diags = diags
                if "id" in msg and isinstance(msg["id"], int):
                    responses[msg["id"]] = msg
                    if {2, 3, 4, 5, 6}.issubset(responses.keys()) and bad_diags:
                        break
            assert {2, 3, 4, 5, 6}.issubset(responses.keys()), f"missing responses: {responses.keys()}"
            hover_res = responses[2].get("result")
            assert isinstance(hover_res, dict) and "contents" in hover_res, f"bad cross-file hover: {responses[2]}"
            def_res = responses[3].get("result")
            assert isinstance(def_res, dict) and str(def_res.get("uri", "")).endswith("helper.ers"), f"bad cross-file definition: {responses[3]}"
            ref_res = responses[4].get("result")
            assert isinstance(ref_res, list) and len({r.get("uri") for r in ref_res if isinstance(r, dict)}) >= 2, f"bad cross-file refs: {responses[4]}"
            assert len(bad_diags) >= 1, "expected diagnostic on nullable deref in bad.ers"
            proc.stdin.write(frame({"jsonrpc": "2.0", "method": "exit", "params": None}))
            proc.stdin.flush()
        finally:
            proc.stdin.close()
            rc = proc.wait(timeout=10)
            assert rc == 0, f"lsp exited {rc}"
    print("PASS eris lsp multi-file smoke")


def test_dwarf(eris: str) -> None:
    with tempfile.TemporaryDirectory(prefix="eris-dwarf-") as td:
        src = Path(td) / "dbg.ers"
        src.write_text("function sq(x: int): int {\n  return x * x;\n}\nconsole.log(sq(7));\n", encoding="utf-8")
        out_bin = Path(td) / "dbg_out"
        env = {**os.environ, "ERIS_DEBUG_INFO": "1"}
        subprocess.run([eris, "build", str(src), "--debug", "-o", str(out_bin)], env=env, check=True)
        out = subprocess.check_output(["readelf", "--debug-dump=info", str(out_bin)], text=True, stderr=subprocess.DEVNULL)
        assert "DW_TAG_compile_unit" in out and "dbg.ers" in out, "missing DWARF compile unit for dbg.ers"
    print("PASS eris DWARF debug info verification")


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
    check_dwarf = "--check-dwarf" in argv
    args = [a for a in argv[1:] if a != "--check-dwarf"]
    eris = args[0] if len(args) >= 1 else os.environ.get("ERIS", "eris")
    test_lsp(eris)
    test_dap(eris)
    if check_dwarf:
        test_dwarf(eris)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
