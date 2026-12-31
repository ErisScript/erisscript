#!/usr/bin/env python3
"""Loopback verification for std:http (plain HTTP and curl-backed HTTPS).

Usage:
    python3 idea/http_https_test.py [path/to/eris]

The repository's std directory is selected automatically unless ERIS_STD_DIR
is already set.
"""
import http.server
import os
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/ping":
            body, ctype, code = b"hello-http-v120", "text/plain", 200
        elif self.path == "/bytes":
            body, ctype, code = b"\x00\x01\xff\xfe\x80\x89PNG", "application/octet-stream", 200
        else:
            body, ctype, code = b"not-found", "text/plain", 404
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        data = self.rfile.read(n)
        probe = self.headers.get("X-Probe", "")
        body = (probe + "|").encode() + data
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        pass


def start_http():
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return httpd, httpd.server_address[1]


def start_https(tmpdir):
    if not shutil.which("openssl"):
        return None, 0, ""
    certfile = os.path.join(tmpdir, "cert.pem")
    keyfile = os.path.join(tmpdir, "key.pem")
    try:
        subprocess.check_call(
            [
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                "-keyout", keyfile, "-out", certfile, "-days", "1",
                "-subj", "/CN=127.0.0.1",
                "-addext", "subjectAltName=IP:127.0.0.1",
                "-addext", "basicConstraints=critical,CA:TRUE",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        httpsd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(certfile, keyfile)
        httpsd.socket = ctx.wrap_socket(httpsd.socket, server_side=True)
        threading.Thread(target=httpsd.serve_forever, daemon=True).start()
        return httpsd, httpsd.server_address[1], certfile
    except Exception as exc:
        print("SKIP HTTPS loopback test:", exc, file=sys.stderr)
        return None, 0, certfile


def main():
    eris = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("ERIS", "eris")
    eris = shutil.which(eris) or eris
    repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    env = os.environ.copy()
    env.setdefault("ERIS_STD_DIR", os.path.join(repo_root, "std"))

    tmpdir = tempfile.mkdtemp(prefix="eris-http-test.")
    ers_path = os.path.join(tmpdir, "http_test.ers")
    httpd, http_port = start_http()
    httpsd, https_port, certfile = start_https(tmpdir)
    try:
        code = [
            'import { httpGet, httpGetBytes, httpPostBytes } from "std:http";',
            'import { TextDecoder, TextEncoder } from "std:encoding";',
            'import { toHex } from "std:bytes";',
            "",
            "const dec = new TextDecoder();",
            "const enc = new TextEncoder();",
            'const headers = new Map<string, string>();',
            'headers.set("X-Probe", "get-probe");',
            "",
            'const plain = httpGet("127.0.0.1", %d, "/ping");' % http_port,
            "console.log(plain.status, plain.body);",
            'const bin = httpGetBytes("127.0.0.1", %d, "/bytes", headers);' % http_port,
            "console.log(bin.status, bin.contentType, toHex(bin.body));",
            'const posted = httpPostBytes("127.0.0.1", %d, "/echo", enc.encode("payload"), headers);' % http_port,
            "console.log(posted.status, dec.decode(posted.body));",
        ]
        expected = [
            "200 hello-http-v120",
            "200 application/octet-stream 0001fffe8089504e47",
            "200 get-probe|payload",
        ]
        if https_port:
            code += [
                'import { httpsGet, httpsGetBytes, httpsRequestBytes } from "std:http";',
                'const sHeaders = new Map<string, string>();',
                'sHeaders.set("X-Probe", "secure-probe");',
                'const secure = httpsGet("127.0.0.1", %d, "/ping", sHeaders);' % https_port,
                "console.log(secure.status, secure.body);",
                'const sbin = httpsGetBytes("127.0.0.1", %d, "/bytes", sHeaders);' % https_port,
                "console.log(sbin.status, toHex(sbin.body));",
                'const sposted = httpsRequestBytes("127.0.0.1", %d, "POST", "/echo", enc.encode("secure-body"), sHeaders);' % https_port,
                "console.log(sposted.status, dec.decode(sposted.body));",
            ]
            expected += [
                "200 hello-http-v120",
                "200 0001fffe8089504e47",
                "200 secure-probe|secure-body",
            ]

        with open(ers_path, "w") as f:
            f.write("\n".join(code) + "\n")

        env["CURL_CA_BUNDLE"] = certfile
        env["NO_PROXY"] = "127.0.0.1,localhost"
        env["no_proxy"] = "127.0.0.1,localhost"
        out = subprocess.check_output(
            [eris, "run", ers_path], text=True, env=env
        ).strip()
        exp = "\n".join(expected)
        if out != exp:
            print("unexpected output:\n--- actual ---\n%s\n--- expected ---\n%s" % (out, exp), file=sys.stderr)
            return 1
        print("PASS std:net / std:http / HTTPS loopback test")
        return 0
    finally:
        httpd.server_close()
        if httpsd is not None:
            httpsd.server_close()
        shutil.rmtree(tmpdir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
