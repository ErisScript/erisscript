---
title: "std:bytes"
description: "ゼロコピー ByteSlice、可変長 ByteBuffer、Hex/Base64 コーデック"
---

# std:bytes

<ApiModule id="bytes" version="v1.5.x" />

## 使い方

### ゼロコピーの ByteSlice で読み取る

`ByteSlice.from` は `uint8[]` のコピーを作らずにビューを作ります。エンディアンを指定した整数読み取りに便利です。

```ers
import { ByteSlice } from "std:bytes";

const data: uint8[] = [0x01, 0x00, 0x02, 0x00, 0x00, 0x00];
const slice = ByteSlice.from(data);

console.log(slice.readU16LE(0)); // 1
console.log(slice.readU32LE(2)); // 2
console.log(slice.slice(0, 2).hex()); // 0100
console.log(slice.length());     // 6
```

### ByteBuffer でバイナリを組み立てる

`ByteBuffer` はメソッドチェーンで書き込める可変長バッファです。`asSlice()` でコピーなしのビュー、`toBytes()` で配列コピーを取得します。

```ers
import { ByteBuffer, fromBase64, fromHex, toBase64, toHex } from "std:bytes";

const buf = ByteBuffer.create()
  .writeU16BE(0x1234)
  .writeU32LE(7)
  .writeUtf8("hi");

console.log(buf.length());           // 8
console.log(buf.hex());              // 1234070000006869
console.log(buf.asSlice().readU16BE(0)); // 4660

const raw = buf.toBytes();
console.log(toBase64(raw));
console.log(fromBase64(toBase64(raw)).length); // 8
console.log(toHex(fromHex("deadbeef")));       // deadbeef
```
