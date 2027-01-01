---
title: "std:log"
description: "Structured logging: levels, text/JSON lines to stderr"
---

# std:log

<ApiModule id="log" version="v1.4.x" />

## Usage

### Levels, structured fields, and JSON output

Logs go to stderr with a default minimum level of `INFO`. Change it with `setLevel(parseLevel("debug"))`, and enable one-JSON-per-line output with `setJsonMode(true)`.

```ers
import { INFO, WARN, info, infoFields, parseLevel, setJsonMode, setLevel, warn } from "std:log";

setLevel(parseLevel("info"));

const fields = new Map<string, string>();
fields.set("user", "sofia");
fields.set("route", "/api/items");

info("server started");
infoFields("request done", fields);
warn("disk nearly full");

// Switch to JSON lines on stderr:
setJsonMode(true);
infoFields("json line", fields);
```
