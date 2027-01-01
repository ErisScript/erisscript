---
title: "std:json"
description: "Typed JSON parsing/stringification and validation"
---

# std:json

<ApiModule id="json" version="v1.3.x" />

## Usage

### Typed parse into an interface and stringify

`parse<T>` / `stringify<T>` wrap the global `JSON.parse<T>` / `JSON.stringify`. `isValidJson` validates syntax without throwing.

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

### Catch malformed JSON and shape mismatches

Malformed input or missing fields throw an `Error` with line/column information.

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
