---
title: "std:log"
description: "構造化ログ：レベル、テキスト/JSON 行を stderr へ"
---

# std:log

<ApiModule id="log" version="v1.4.x" />

## 使い方

### レベル制御・構造化フィールド・JSON 出力

ログは stderr に出力されます。既定の最小レベルは `INFO` です。`setLevel(parseLevel("debug"))` で変更でき、`setJsonMode(true)` で 1 行 1 JSON に切り替えます。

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
