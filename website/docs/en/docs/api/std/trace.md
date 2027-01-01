---
title: "std:trace"
description: "Span timing with W3C / OpenTelemetry trace and span ids"
---

# std:trace

<ApiModule id="trace" version="v1.4.x" />

## Usage

### Parent/child spans and durations

Open a root span with `startSpan`, then start child spans in the same trace with `child()`. `end()` returns elapsed milliseconds (idempotent).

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

### Continuing an incoming traceparent

Parse a W3C Trace Context header with `parseTraceparent` and continue the trace with `startSpanWithContext`.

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
