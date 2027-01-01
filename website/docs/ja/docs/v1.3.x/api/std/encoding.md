---
title: "std:encoding"
description: "厳格な UTF-8 TextEncoder / TextDecoder"
---

# std:encoding

<ApiModule id="encoding" version="v1.3.x" />

## 使い方

### UTF-8 エンコードとデコード

`TextEncoder.encode` は UTF-8 バイト列を返し、`TextDecoder.decode` は常に UTF-8 を検証します。不正なバイト列は最初の不正位置を含む `Error` を投げます。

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
