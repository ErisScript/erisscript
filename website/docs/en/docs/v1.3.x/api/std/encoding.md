---
title: "std:encoding"
description: "Strict UTF-8 TextEncoder / TextDecoder"
---

# std:encoding

<ApiModule id="encoding" version="v1.3.x" />

## Usage

### UTF-8 encode and decode

`TextEncoder.encode` produces UTF-8 bytes; `TextDecoder.decode` always validates UTF-8 and throws an `Error` naming the first invalid byte.

```ers
import { TextDecoder, TextEncoder } from "std:encoding";

const enc = new TextEncoder();
const dec = new TextDecoder();

const bytes = enc.encode("ErisScript 日本語");
console.log(bytes.length);           // 22 (UTF-8 bytes)
console.log(dec.decode(bytes));      // ErisScript 日本語

try {
  dec.decode([0xff]);
} catch (e) {
  console.log(e.message);            // invalid UTF-8 at byte 0
}
```
