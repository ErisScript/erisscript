---
title: "std:json"
description: "型付き JSON パース／シリアライズ・妥当性検査"
---

# std:json

<ApiModule id="json" version="v1.4.x" />

## 使い方

### interface への型付きパースと再シリアライズ

`parse<T>` / `stringify<T>` はグローバル `JSON.parse<T>` / `JSON.stringify` のラッパーです。`isValidJson` は例外を投げずに構文だけを検証します。

```ers
import { isValidJson, parse, stringify } from "std:json";

interface Config {
  name: string;
  port: int;
  debug: bool;
  tags: string[];
}

const text = '{"name":"api","port":8080,"debug":false,"tags":["eris"]}';
console.log(isValidJson(text));      // true
console.log(isValidJson("{oops"));   // false

const cfg = parse<Config>(text);
console.log(cfg.name, cfg.port, cfg.debug, cfg.tags[0]);

cfg.port = 9090;
console.log(stringify(cfg));
```

### 不正な JSON・型不一致の捕捉

不正な構文やフィールド不足は行・列番号付きの `Error` として投げられます。

```ers
import { parse } from "std:json";

interface Point {
  x: int;
  y: int;
}

try {
  const p = parse<Point>('{"x":1}');
  console.log(p.x, p.y);
} catch (e) {
  console.log(e.message);
}
```
