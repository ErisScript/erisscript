#!/usr/bin/env bash
# Automated verification suite for ErisScript v1.2.0 (Phases 1-4).
# Usage: ERIS=/path/to/eris bash scripts/verify_v120.sh
set -euo pipefail
cd "$(dirname "$0")/.."

ERIS="${ERIS:-eris}"
if [ -x "$ERIS" ]; then
    ERIS_ABS="$(cd "$(dirname "$ERIS")" && pwd)/$(basename "$ERIS")"
else
    ERIS_ABS="$(command -v "$ERIS")"
fi

export ERIS_RUNTIME="${ERIS_RUNTIME:-$PWD/selfhost/runtime/build/liberis_rt_self.a}"
export ERIS_STD_DIR="${ERIS_STD_DIR:-$PWD/std}"
export ERIS_C_INCLUDE="${ERIS_C_INCLUDE:-$PWD/selfhost:/usr/include}"
if [ -f "$PWD/selfhost/runtime/wasm/build/liberis_rt_wasm.a" ] && [ -z "${ERIS_WASM_RUNTIME:-}" ]; then
    export ERIS_WASM_RUNTIME="$PWD/selfhost/runtime/wasm/build/liberis_rt_wasm.a"
fi

TMP_DIR="$(mktemp -d /tmp/eris_v120_verify.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "=== 1. Strict C runtime compile check ==="
CC_CHECK="${CC_CHECK:-gcc}"
for f in rt_abi.c rt_os.c sync_shim.c wasm_host.c rt_net.c; do
    "$CC_CHECK" -O2 -Werror -Wall -Wextra -Wformat=2 -Wshadow -Wundef -Wpointer-arith -Wcast-qual \
        -fsyntax-only "selfhost/runtime/$f"
    echo "PASS C strict: selfhost/runtime/$f"
done

echo "=== 2. Shell script syntax check ==="
for s in scripts/*.sh selfhost/runtime/build.sh selfhost/runtime/wasm/build_wasm.sh tests/run_tests.sh; do
    [ -f "$s" ] || continue
    bash -n "$s"
    echo "PASS bash -n: $s"
done

echo "=== 3. Phase 1-4 regression test cases ==="
for name in generic_class_multi std_bytes_crypto std_sync_mutex std_ui_jsx_signal runtime_sso; do
    src="tests/cases/${name}.ers"
    exp="tests/cases/${name}.expected"
    out="$("$ERIS_ABS" run "$src")"
    if [ "$out" != "$(cat "$exp")" ]; then
        echo "FAIL $src" >&2
        echo "--- expected ---" >&2
        cat "$exp" >&2
        echo "--- actual ---" >&2
        printf '%s\n' "$out" >&2
        exit 1
    fi
    echo "PASS $src"
done

echo "=== 4. eris fmt test ==="
cat > "$TMP_DIR/unfmt.ers" <<'EOF'
function add(a:int,b:int):int{
if(a>0){return a+b;}
return b;
}
console.log(add(2,3));
EOF
"$ERIS_ABS" fmt --write "$TMP_DIR/unfmt.ers"
"$ERIS_ABS" fmt --check "$TMP_DIR/unfmt.ers"
fmt_out="$("$ERIS_ABS" run "$TMP_DIR/unfmt.ers")"
if [ "$fmt_out" != "5" ]; then
    echo "FAIL fmt run output: $fmt_out" >&2
    exit 1
fi
echo "PASS eris fmt --write / --check / run"

echo "=== 5. eris lsp JSON-RPC 2.0 test ==="
python3 - "$ERIS_ABS" <<'PY'
import json, subprocess, sys

eris = sys.argv[1]
proc = subprocess.Popen(
    [eris, "lsp"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
)

def send(obj):
    data = json.dumps(obj).encode("utf-8")
    proc.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode("ascii") + data)
    proc.stdin.flush()

def recv():
    headers = {}
    while True:
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError("EOF from eris lsp")
        line = line.decode("ascii").strip()
        if not line:
            break
        k, v = line.split(":", 1)
        headers[k.strip().lower()] = v.strip()
    n = int(headers["content-length"])
    return json.loads(proc.stdout.read(n).decode("utf-8"))

send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}})
init_resp = recv()
assert "capabilities" in init_resp.get("result", {}), f"bad init response: {init_resp}"

send({
    "jsonrpc": "2.0",
    "method": "textDocument/didOpen",
    "params": {
        "textDocument": {
            "uri": "file:///tmp/test.ers",
            "languageId": "erisscript",
            "version": 1,
            "text": 'import { } from "std:',
        }
    },
})
# Drain publishDiagnostics notification if sent before completion response.
send({
    "jsonrpc": "2.0",
    "id": 2,
    "method": "textDocument/completion",
    "params": {
        "textDocument": {"uri": "file:///tmp/test.ers"},
        "position": {"line": 0, "character": 21},
    },
})
comp_resp = None
for _ in range(5):
    msg = recv()
    if msg.get("id") == 2:
        comp_resp = msg
        break
assert comp_resp is not None, "missing completion response"
items = comp_resp.get("result", [])
if isinstance(items, dict):
    items = items.get("items", [])
labels = [it.get("label", "") for it in items]
assert any("std:" in l for l in labels), f"expected std: completion, got {labels[:10]}"

send({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": None})
for _ in range(5):
    msg = recv()
    if msg.get("id") == 3:
        break
send({"jsonrpc": "2.0", "method": "exit"})
rc = proc.wait(timeout=10)
assert rc == 0, f"lsp exited with {rc}: {proc.stderr.read().decode()}"
print("PASS eris lsp JSON-RPC 2.0")
PY

echo "=== 6. Wasm32 Zed extension build & export check ==="
if [ -n "${ERIS_WASM_RUNTIME:-}" ] && [ -f "$ERIS_WASM_RUNTIME" ]; then
    "$ERIS_ABS" build editors/zed/src/lib.ers --target wasm32 --release -o "$TMP_DIR/zed_ext.wasm"
    if command -v node >/dev/null 2>&1; then
        node - "$TMP_DIR/zed_ext.wasm" "$PWD/selfhost/runtime/wasm/eris_wasm.js" <<'JS'
const fs = require("fs");
const { pathToFileURL } = require("url");
const wasmPath = process.argv[2];
const loaderPath = process.argv[3];
(async () => {
  const { loadErisWasm } = await import(pathToFileURL(loaderPath).href);
  const bytes = fs.readFileSync(wasmPath);
  const { exports: ex } = await loadErisWasm(bytes);
  const req = [
    "eris_zed_extension_version",
    "eris_zed_lsp_command_len",
    "eris_zed_lsp_command_byte",
    "eris_zed_lsp_arg_count",
    "eris_zed_lsp_supports_ext",
  ];
  for (const name of req) {
    if (typeof ex[name] !== "function") {
      throw new Error(`missing export: ${name}`);
    }
  }
  const cmd = [];
  const len = Number(ex.eris_zed_lsp_command_len());
  for (let i = 0; i < len; i++) {
    cmd.push(String.fromCharCode(Number(ex.eris_zed_lsp_command_byte(BigInt(i)))));
  }
  if (cmd.join("") !== "eris") throw new Error(`unexpected command: ${cmd.join("")}`);
  if (Number(ex.eris_zed_lsp_arg_count()) !== 1) throw new Error("unexpected arg count");
  if (Number(ex.eris_zed_lsp_supports_ext(101n, 114n, 115n)) !== 1) throw new Error("ers not supported");
  if (Number(ex.eris_zed_lsp_supports_ext(120n, 121n, 122n)) !== 0) throw new Error("xyz falsely supported");
  console.log("PASS zed extension wasm exports");
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
JS
    else
        echo "SKIP node export check (node not installed)"
    fi
else
    echo "SKIP wasm32 build (liberis_rt_wasm.a not found)"
fi

echo "=== 7. Incremental cycle GC & std:wasm smoke test ==="
cat > "$TMP_DIR/gc_test.ers" <<'EOF'
import { eris_gc_collect, eris_gc_step } from "c:runtime/rt_os.h";

class Node {
  id: int;
  peer: Node? = null;
  constructor(id: int) {
    this.id = id;
  }
}

function makeCycles(n: int): void {
  for (let i = 0; i < n; i++) {
    const a = new Node(i);
    const b = new Node(i + 1);
    a.peer = b;
    b.peer = a;
  }
}

makeCycles(200);
unsafe {
  const stepped = eris_gc_step(64);
  const collected = eris_gc_collect();
  console.log(stepped >= 0 && collected >= 0);
}
EOF
gc_out="$("$ERIS_ABS" run "$TMP_DIR/gc_test.ers")"
if [ "$gc_out" != "true" ]; then
    echo "FAIL cycle GC output: $gc_out" >&2
    exit 1
fi
echo "PASS cycle GC smoke test"

# Minimal valid wasm module exporting add(i32, i32) -> i32
python3 - "$TMP_DIR/add.wasm" <<'PY'
import sys
wasm = bytes([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    # type section: (i32, i32) -> i32
    0x01, 0x07, 0x01, 0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f,
    # func section: 1 func of type 0
    0x03, 0x02, 0x01, 0x00,
    # memory section: 1 memory min=1 max=2
    0x05, 0x04, 0x01, 0x01, 0x01, 0x02,
    # export section: "add" -> func 0
    0x07, 0x07, 0x01, 0x03, 0x61, 0x64, 0x64, 0x00, 0x00,
    # code section: local.get 0, local.get 1, i32.add, end
    0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6a, 0x0b,
])
with open(sys.argv[1], "wb") as f:
    f.write(wasm)
PY
cat > "$TMP_DIR/wasm_test.ers" <<EOF
import { WasmInstance } from "std:wasm";

const m = WasmInstance.loadFile("$TMP_DIR/add.wasm");
m.setMaxMemoryPages(2);
m.setFuel(10000);
console.log(m.call("add", [17, 25]));
console.log(m.remainingFuel() > 0 && m.remainingFuel() < 10000);
m.writeString(0, "eris-wasm");
console.log(m.readString(0, 9));
m.close();
EOF
wasm_out="$("$ERIS_ABS" run "$TMP_DIR/wasm_test.ers")"
if [ "$wasm_out" != "$(printf '42\ntrue\neris-wasm')" ]; then
    echo "FAIL std:wasm output: $wasm_out" >&2
    exit 1
fi
echo "PASS std:wasm fuel/memory/marshaling smoke test"

echo "=== 8. std:net / std:http loopback test ==="
python3 - "$ERIS_ABS" "$TMP_DIR/http_test.ers" <<'PY'
import http.server, socketserver, subprocess, sys, threading

eris, ers_path = sys.argv[1], sys.argv[2]

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b"hello-http-v120"
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, fmt, *args):
        pass

httpd = socketserver.TCPServer(("127.0.0.1", 0), Handler)
port = httpd.server_address[1]
t = threading.Thread(target=httpd.handle_request, daemon=True)
t.start()

with open(ers_path, "w") as f:
    f.write(f'''import {{ httpGet }} from "std:http";
const res = httpGet("127.0.0.1", {port}, "/ping");
console.log(res.status);
console.log(res.body);
''')

try:
    out = subprocess.check_output([eris, "run", ers_path], text=True).strip()
finally:
    httpd.server_close()

assert out == "200\nhello-http-v120", f"unexpected http output: {out!r}"
print("PASS std:net / std:http loopback test")
PY

echo "=== 9. std:sqlite end-to-end test ==="
if [ -f /usr/include/sqlite3.h ]; then
    cat > "$TMP_DIR/sqlite_test.ers" <<'EOF'
import { Database } from "std:sqlite";

const db = Database.open(":memory:");
db.exec("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)");
db.exec("INSERT INTO items (id, name) VALUES (1, 'alpha')");
db.exec("INSERT INTO items (id, name) VALUES (2, 'beta')");
const rows = db.query("SELECT id, name FROM items ORDER BY id");
console.log(rows.length);
console.log(rows[0].get("name") ?? "");
console.log(rows[1].get("id") ?? "");
console.log(rows[0].get("missing") === null);
let caught = false;
try {
  db.exec("SELECT * FROM nonexistent_table");
} catch (e) {
  caught = e.message.includes("nonexistent_table");
}
console.log(caught);
db.close();
EOF
    "$ERIS_ABS" build "$TMP_DIR/sqlite_test.ers" --link sqlite3 -o "$TMP_DIR/sqlite_test"
    sq_out="$("$TMP_DIR/sqlite_test")"
    if [ "$sq_out" != "$(printf '2\nalpha\n2\ntrue\ntrue')" ]; then
        echo "FAIL std:sqlite output: $sq_out" >&2
        exit 1
    fi
    echo "PASS std:sqlite end-to-end test"
else
    echo "SKIP std:sqlite (/usr/include/sqlite3.h not found)"
fi

echo "=== 10. eris pkg git dependency test ==="
if command -v git >/dev/null 2>&1; then
    mkdir -p "$TMP_DIR/my-lib/src" "$TMP_DIR/my-app/src"
    cat > "$TMP_DIR/my-lib/eris.toml" <<'EOF'
[package]
name = "my_lib"
version = "0.1.0"
entry = "src/lib.ers"
EOF
    cat > "$TMP_DIR/my-lib/src/lib.ers" <<'EOF'
export function greet(who: string): string {
  return `hello-git:${who}`;
}
EOF
    git -C "$TMP_DIR/my-lib" init -q
    git -C "$TMP_DIR/my-lib" config user.email "test@example.com"
    git -C "$TMP_DIR/my-lib" config user.name "Test"
    git -C "$TMP_DIR/my-lib" add .
    git -C "$TMP_DIR/my-lib" commit -q -m "init"

    cat > "$TMP_DIR/my-app/eris.toml" <<EOF
[package]
name = "my_app"
version = "0.1.0"
entry = "src/main.ers"

[dependencies]
my_lib = { git = "$TMP_DIR/my-lib" }
EOF
    cat > "$TMP_DIR/my-app/src/main.ers" <<'EOF'
import { greet } from "my_lib";
console.log(greet("eris"));
EOF
    ERIS_HOME="$TMP_DIR/eris-home" "$ERIS_ABS" pkg resolve "$TMP_DIR/my-app"
    grep -q 'source = "git+' "$TMP_DIR/my-app/eris.lock"
    git_out="$(ERIS_HOME="$TMP_DIR/eris-home" "$ERIS_ABS" run "$TMP_DIR/my-app/src/main.ers")"
    if [ "$git_out" != "hello-git:eris" ]; then
        echo "FAIL git dep output: $git_out" >&2
        exit 1
    fi
    echo "PASS eris pkg git dependency test"
else
    echo "SKIP eris pkg git dependency test (git not installed)"
fi

echo "=== 11. Memory leak RSS regression check ==="
"$ERIS_ABS" build tests/memory_stress.ers --release -o "$TMP_DIR/memory_stress"
python3 - "$TMP_DIR/memory_stress" <<'PY'
import os, subprocess, sys
p = subprocess.Popen([sys.argv[1]], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
_, status, ru = os.wait4(p.pid, 0)
rc = os.waitstatus_to_exitcode(status)
out = p.stdout.read().decode().strip()
err = p.stderr.read().decode().strip()
assert rc == 0, f"memory_stress exited {rc}: {err}"
assert out == "6292890", f"unexpected memory_stress output: {out!r}"
assert ru.ru_maxrss < 20480, f"memory_stress RSS too high: {ru.ru_maxrss} KB"
print(f"PASS memory_stress RSS: {ru.ru_maxrss} KB (< 20480 KB)")
PY

EXPECTED_VER="$(grep -oP 'ERIS_VERSION: string = "\K[^"]+' selfhost/pkg.ers)"
echo "=== 12. Version check ($EXPECTED_VER) ==="
ver_out="$("$ERIS_ABS" --version)"
if [ "$ver_out" != "eris $EXPECTED_VER" ]; then
    echo "FAIL expected 'eris $EXPECTED_VER', got '$ver_out'" >&2
    exit 1
fi
echo "PASS version check: $ver_out"

echo "=== 13. Prototype extensions (release) ==="
"$ERIS_ABS" build tests/cases/proto_extensions.ers --release -o "$TMP_DIR/proto_extensions"
proto_out="$("$TMP_DIR/proto_extensions")"
proto_exp="$(cat tests/cases/proto_extensions.expected)"
if [ "$proto_out" != "$proto_exp" ]; then
    echo "FAIL proto_extensions mismatch" >&2
    diff -u <(printf '%s\n' "$proto_exp") <(printf '%s\n' "$proto_out") >&2 || true
    exit 1
fi
echo "PASS proto_extensions (release)"

echo "=== 14. eris.toml [build] config & CLI override ==="
mkdir -p "$TMP_DIR/build-cfg/src"
cat > "$TMP_DIR/build-cfg/eris.toml" <<'EOF'
[package]
name = "cfg_app"
version = "0.1.0"
entry = "src/main.ers"

[build]
out = "dist/cfg_out"
mode = "release"
opt_level = 2
cpu = "generic"
timings = true
include_dirs = [
  "src"
]
EOF
cat > "$TMP_DIR/build-cfg/src/main.ers" <<'EOF'
console.log("cfg-build-ok");
EOF
(cd "$TMP_DIR/build-cfg" && "$ERIS_ABS" check && "$ERIS_ABS" build 2>"$TMP_DIR/cfg.err")
if [ ! -x "$TMP_DIR/build-cfg/dist/cfg_out" ]; then
    echo "FAIL [build] out binary not produced" >&2
    exit 1
fi
grep -q "\[eris build\]" "$TMP_DIR/cfg.err" || { echo "FAIL timings from eris.toml did not fire" >&2; exit 1; }
cfg_out="$("$TMP_DIR/build-cfg/dist/cfg_out")"
[ "$cfg_out" = "cfg-build-ok" ] || { echo "FAIL cfg_out output: $cfg_out" >&2; exit 1; }
(cd "$TMP_DIR/build-cfg" && "$ERIS_ABS" build src/main.ers -o "$TMP_DIR/cli_override" --no-config)
[ "$("$TMP_DIR/cli_override")" = "cfg-build-ok" ] || { echo "FAIL --no-config override" >&2; exit 1; }
cfg_run="$(cd "$TMP_DIR/build-cfg" && "$ERIS_ABS" run)"
[ "$cfg_run" = "cfg-build-ok" ] || { echo "FAIL fileless eris run: $cfg_run" >&2; exit 1; }
echo "PASS eris.toml [build] config & CLI override"

echo "=== 15. eris install / -r / git / registry search & install ==="
mkdir -p "$TMP_DIR/reg-pkg/hello-reg-1.0.0/src" "$TMP_DIR/reg-srv/packages/h" "$TMP_DIR/reg-app/src"
cat > "$TMP_DIR/reg-pkg/hello-reg-1.0.0/eris.toml" <<'EOF'
[package]
name = "hello-reg"
version = "1.0.0"
entry = "src/lib.ers"
EOF
cat > "$TMP_DIR/reg-pkg/hello-reg-1.0.0/src/lib.ers" <<'EOF'
export function hi(name: string): string {
  return `hi-reg:${name}`;
}
EOF
tar -czf "$TMP_DIR/reg-srv/hello-reg-1.0.0.tar.gz" -C "$TMP_DIR/reg-pkg" hello-reg-1.0.0
REG_SHA="$(sha256sum "$TMP_DIR/reg-srv/hello-reg-1.0.0.tar.gz" | awk '{print $1}')"

python3 - "$TMP_DIR/reg-srv" "$REG_SHA" <<'PY'
import json, os, sys
srv, sha = sys.argv[1], sys.argv[2]
with open(os.path.join(srv, "port.txt"), "w") as f:
    f.write("")
PY

python3 - "$TMP_DIR/reg-srv" "$REG_SHA" "$TMP_DIR/reg-app" "$ERIS_ABS" "$TMP_DIR/reg-home" <<'PY'
import functools, http.server, json, os, subprocess, sys, threading

srv, sha, app, eris, ehome = sys.argv[1:6]
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=srv)
class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=srv, **kw)
    def log_message(self, *a):
        pass

httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), QuietHandler)
port = httpd.server_address[1]
base = f"http://127.0.0.1:{port}"

meta = {
    "name": "hello-reg",
    "description": "Sample registry package",
    "repository": "https://github.com/ErisScript/hello-reg",
    "license": "MIT",
    "authors": ["Tester"],
    "keywords": ["sample", "hello"],
    "latest": "1.0.0",
    "versions": {
        "1.0.0": {
            "tag": "v1.0.0",
            "tarball": f"{base}/hello-reg-1.0.0.tar.gz",
            "sha256": sha,
            "eris": ">=1.3.0",
        }
    }
}
idx = {
    "schemaVersion": 1,
    "count": 1,
    "packages": [{
        "name": "hello-reg",
        "description": "Sample registry package",
        "repository": "https://github.com/ErisScript/hello-reg",
        "license": "MIT",
        "authors": ["Tester"],
        "keywords": ["sample", "hello"],
        "latest": "1.0.0",
        "versionCount": 1,
        "path": "packages/h/hello-reg.json",
    }]
}
with open(os.path.join(srv, "packages", "h", "hello-reg.json"), "w") as f:
    json.dump(meta, f)
with open(os.path.join(srv, "index.json"), "w") as f:
    json.dump(idx, f)
cur_ver = subprocess.check_output([eris, "--version"], text=True).strip().split()[-1]
with open(os.path.join(srv, "release.json"), "w") as f:
    json.dump({"tag_name": f"v{cur_ver}", "assets": []}, f)

t = threading.Thread(target=httpd.serve_forever, daemon=True)
t.start()
try:
    env = os.environ.copy()
    env["ERIS_HOME"] = ehome
    env["ERIS_REGISTRY_URL"] = base
    env["ERIS_UPDATE_API_URL"] = f"{base}/release.json"

    s_out = subprocess.check_output([eris, "search", "hello"], env=env, text=True)
    assert "hello-reg (v1.0.0)" in s_out, f"bad search output: {s_out!r}"

    with open(os.path.join(app, "eris.toml"), "w") as f:
        f.write('[package]\nname = "reg_app"\nversion = "0.1.0"\nentry = "src/main.ers"\n')
    with open(os.path.join(app, "src", "main.ers"), "w") as f:
        f.write('import { hi } from "hello-reg";\nconsole.log(hi("registry"));\n')

    subprocess.check_call([eris, "install", "hello-reg"], cwd=app, env=env)
    with open(os.path.join(app, "eris.toml")) as f:
        toml_txt = f.read()
    assert 'hello-reg = "1.0.0"' in toml_txt, f"eris.toml not updated: {toml_txt!r}"
    assert os.path.exists(os.path.join(app, "eris.lock")), "missing eris.lock"

    r_out = subprocess.check_output([eris, "run"], cwd=app, env=env, text=True).strip()
    assert r_out == "hi-reg:registry", f"unexpected app output: {r_out!r}"

    # Manifest install (-r)
    subprocess.check_call([eris, "install", "-r", os.path.join(app, "eris.toml")], env=env)

    # Update --check against mock API
    u_out = subprocess.check_output([eris, "update", "--check"], env=env, text=True)
    assert "eris is up to date." in u_out, f"bad update --check output: {u_out!r}"
    print("PASS registry search, install, -r, and update --check")
finally:
    httpd.shutdown()
PY

echo "=== ALL v1.3.0 VERIFICATIONS PASSED ==="
