---
title: "std:trace"
description: "W3C / OpenTelemetry 互換のトレース・スパン ID とスパン計測"
---

# std:trace

<ApiModule id="trace" version="v1.5.x" />

## 使い方

### スパンの親子関係と所要時間

`startSpan` でルートスパンを開き、`child()` で同じトレースの子スパンを開始します。`end()` は所要ミリ秒を返します（複数回呼んでも同じ値）。

```ers
import { startSpan, traceparent } from "std:trace";

const root = startSpan("GET /api/items");
const db = root.child("db.query");

// ... do the work ...

const dbMs = db.end();
console.log("db took", dbMs, "ms");
const rootMs = root.end();
console.log("total took", rootMs, "ms");
console.log(traceparent(db.context())); // 00-<traceId>-<spanId>-01
```

### 受信した traceparent の継続

`parseTraceparent` で W3C Trace Context ヘッダを解析し、`startSpanWithContext` で既存トレースを引き継ぎます。

```ers
import { parseTraceparent, startSpanWithContext, traceparent } from "std:trace";

const incoming = "00-0af7651916cd43dd8448eb211c80319c-b9c7c989b97918e1-01";
const ctx = parseTraceparent(incoming);
if (ctx !== null) {
  const span = startSpanWithContext("handle-request", ctx);
  console.log(span.traceId); // 0af7651916cd43dd8448eb211c80319c
  console.log(traceparent(span.context()));
  span.end();
}
```
