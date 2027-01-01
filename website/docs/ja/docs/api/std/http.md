---
title: "std:http"
description: "std:net 上の軽量 HTTP/1.1 クライアント・サーバーと HTTPS クライアント"
---

# std:http

<ApiModule id="http" version="v1.4.x" />

## 使い方

### HTTP サーバーを立てる（HttpServer + HttpRouter）

`HttpServer.bind(host, port)` がソケットを開き、`serve(handler)` が接続ごとに `HttpRequest` を渡します。`HttpRouter` は `method + パス（クエリを除く）` が完全一致するルートへ振り分け、未一致なら `HttpResponse.notFound()` を返します。`parseQuery(req.path)` で `?limit=3` などのクエリを取り出せます。`serve` は 1 接続ずつ順番に処理するブロッキングループです。

```ers
import { HttpRequest, HttpResponse, HttpRouter, HttpServer, parseQuery } from "std:http";

const router = new HttpRouter()
  .get("/ping", (req: HttpRequest): HttpResponse => {
    return HttpResponse.text("pong");
  })
  .get("/api/items", (req: HttpRequest): HttpResponse => {
    const query = parseQuery(req.path);
    const limit = query.get("limit") ?? "10";
    return HttpResponse.json('{"items":["a","b"],"limit":' + limit + '}');
  })
  .post("/echo", (req: HttpRequest): HttpResponse => {
    const contentType = req.header("content-type") ?? "(none)";
    return HttpResponse.text("body=" + req.body + " type=" + contentType);
  })
  .route("DELETE", "/api/items/1", (req: HttpRequest): HttpResponse => {
    return HttpResponse.text("deleted");
  });

const server = HttpServer.bind("127.0.0.1", 8080);
const port = server.localPort().toString();
console.log("listening on http://127.0.0.1:" + port);
console.log("try: curl http://127.0.0.1:" + port + "/api/items?limit=3");

// Blocks forever, handling one connection at a time:
server.serve((req: HttpRequest): HttpResponse => router.handle(req));
```

`localhost` ではなく `127.0.0.1` を bind するとファイアウォールの確認を避けられます。`HttpServer.close()` で待ち受けを閉じられます。

### curl で動作を確かめる

サーバーを起動したまま別ターミナルから curl でアクセスします。`HttpRouter` のルートはメソッドとパスが完全一致する点に注意してください。

```bash
# Start the server from the example above first (eris run server.ers)

curl http://127.0.0.1:8080/ping
# pong

curl "http://127.0.0.1:8080/api/items?limit=3"
# {"items":["a","b"],"limit":3}

curl -X POST http://127.0.0.1:8080/echo \
  -H "Content-Type: text/plain" \
  -d "hello"
# body=hello type=text/plain

curl -X DELETE http://127.0.0.1:8080/api/items/1
# deleted

curl -i http://127.0.0.1:8080/missing
# HTTP/1.1 404 Not Found ...
```

### HTTP クライアント（httpGet / httpPost / httpRequest）

クライアント関数は同期的にリクエストを送り、`HttpResponse`（`status`, `statusText`, `contentType`, `body`）を返します。第 1 引数はホスト、第 2 引数はポート番号です（URL ではありません）。

```ers
import { httpGet, httpPost, httpRequest } from "std:http";

// GET http://127.0.0.1:8080/ping
const ping = httpGet("127.0.0.1", 8080, "/ping");
console.log(ping.status, ping.statusText); // 200 OK
console.log(ping.body);                    // pong
console.log(ping.contentType);             // text/plain; charset=utf-8

// POST with a text body
const echo = httpPost("127.0.0.1", 8080, "/echo", "hello");
console.log(echo.body); // body=hello type=(none)

// Any HTTP method
const del = httpRequest("127.0.0.1", 8080, "DELETE", "/api/items/1", "");
console.log(del.body); // deleted
```

### リクエストの読み方とレスポンスヘルパー

`req.method` / `req.path` / `req.body` と `req.header(name)`（大文字小文字を区別しない、無ければ `null`）でリクエストを調べます。レスポンスは `HttpResponse.text` / `json` / `notFound` / `badRequest` / `internalError` で作れます。

```ers
import { HttpRequest, HttpResponse, parseQuery } from "std:http";

function handle(req: HttpRequest): HttpResponse {
  if (req.method === "GET" && req.path.startsWith("/hello")) {
    const q = parseQuery(req.path);
    const name = q.get("name") ?? "world";
    return HttpResponse.text("Hello, " + name);
  }
  if (req.method === "POST" && req.path === "/submit") {
    if (req.body.length === 0) {
      return HttpResponse.badRequest("empty body");
    }
    const auth = req.header("authorization");
    if (auth === null) {
      return HttpResponse.badRequest("missing authorization");
    }
    return HttpResponse.json('{"ok":true}');
  }
  return HttpResponse.notFound();
}

const demo = handle(new HttpRequest("GET", "/hello?name=eris", "HTTP/1.1", [], [], ""));
console.log(demo.status, demo.body); // 200 Hello, eris
```

### 生の HTTP/1.1 をパース・整形する

`parseHttpRequest(raw)` は `HttpRequest` に、`formatHttpResponse(res)` はワイヤ形式の文字列に変換します。自分でソケットを扱う場合や、テストでリクエストを組み立てる場合に使います。

```ers
import { HttpResponse, formatHttpResponse, parseHttpRequest } from "std:http";

// Parse a raw HTTP/1.1 request (as read from a TcpStream).
const raw = "GET /health?verbose=1 HTTP/1.1\r\nHost: localhost\r\nUser-Agent: demo\r\n\r\n";
const req = parseHttpRequest(raw);
console.log(req.method, req.path, req.version); // GET /health?verbose=1 HTTP/1.1
console.log(req.header("host"));               // localhost

// Serialize a response to the wire format.
console.log(formatHttpResponse(HttpResponse.text("ok")));
```

### バイナリ本文と追加ヘッダー（v1.4+）

`httpGetBytes` / `httpPostBytes` / `httpRequestBytes` は本文を `uint8[]` で扱い、`Map<string, string>` のヘッダーを送れます。戻り値は `HttpBytesResponse`（`body: uint8[]`）です。

```ers
import { HttpBytesResponse, httpGetBytes, httpPostBytes } from "std:http";
import { TextDecoder } from "std:encoding";

const headers = new Map<string, string>();
headers.set("Accept", "application/octet-stream");

// GET raw bytes with extra request headers
const file: HttpBytesResponse = httpGetBytes("127.0.0.1", 8080, "/file.bin", headers);
console.log(file.status, file.contentType, file.body.length);

// POST raw bytes with extra request headers
const upload = httpPostBytes("127.0.0.1", 8080, "/upload", [1, 2, 3], headers);
console.log(upload.status);
console.log(new TextDecoder().decode(upload.body));
```

### HTTPS クライアント（v1.4+）

`httpsGet` / `httpsPost` / `httpsRequest` などは TLS をシステムの `curl` コマンドに委譲します。`curl` が `PATH` にある必要があり、リダイレクトは追跡しません。`headers` は `Name: Value` の `Map<string, string>` です。

```ers
import { httpsGet, httpsPost } from "std:http";

const headers = new Map<string, string>();
headers.set("User-Agent", "eris-demo/1.0");

const res = httpsGet("example.com", 443, "/", headers);
console.log(res.status, res.contentType);
console.log(res.body.length);

const post = httpsPost("httpbin.org", 443, "/post", '{"hello":"eris"}', headers);
console.log(post.status);
```
