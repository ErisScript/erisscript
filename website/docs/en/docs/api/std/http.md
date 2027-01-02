---
title: "std:http"
description: "Lightweight HTTP/1.1 client and server built on std:net, plus an HTTPS client"
---

# std:http

<ApiModule id="http" version="v1.5.x" />

## Usage

### Run an HTTP server (HttpServer + HttpRouter)

`HttpServer.bind(host, port)` opens a listener and `serve(handler)` passes each connection as an `HttpRequest`. `HttpRouter` matches the exact `method + path (without query)` and returns `HttpResponse.notFound()` otherwise. Use `parseQuery(req.path)` for query parameters such as `?limit=3`. `serve` is a blocking loop handling one connection at a time.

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

Bind to `127.0.0.1` instead of `localhost` to avoid firewall prompts. Use `HttpServer.close()` to stop listening.

### Test the server with curl

Keep the server running and query it from another terminal with curl. Note that `HttpRouter` matches the exact method and path.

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

### HTTP client (httpGet / httpPost / httpRequest)

Client functions are synchronous and return an `HttpResponse` (`status`, `statusText`, `contentType`, `body`). The first argument is a host and the second is a port number, not a URL.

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

### Reading requests and response helpers

Inspect requests with `req.method` / `req.path` / `req.body` and `req.header(name)` (case-insensitive, `null` when absent). Build responses with `HttpResponse.text` / `json` / `notFound` / `badRequest` / `internalError`.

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

### Parse and format raw HTTP/1.1

`parseHttpRequest(raw)` converts wire text into an `HttpRequest`, and `formatHttpResponse(res)` converts a response back to wire format — useful with raw sockets or in tests.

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

### Binary bodies and extra headers (v1.4+)

`httpGetBytes` / `httpPostBytes` / `httpRequestBytes` use `uint8[]` bodies and accept a `Map<string, string>` of headers. They return `HttpBytesResponse` (`body: uint8[]`).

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

### HTTPS client (v1.4+)

`httpsGet` / `httpsPost` / `httpsRequest` delegate TLS to the system `curl` executable, which must be on `PATH`; redirects are not followed. `headers` is a `Map<string, string>` of `Name: Value` entries.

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
