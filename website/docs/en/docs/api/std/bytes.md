---
title: "std:bytes"
description: "Zero-copy ByteSlice, growable ByteBuffer, Hex/Base64 codecs"
---

# std:bytes

<ApiModule id="bytes" version="v1.5.x" />

## Usage

### Read values with a zero-copy ByteSlice

`ByteSlice.from` creates a view without copying the `uint8[]`, with explicit endianness readers.

```ers
import { ByteSlice } from "std:bytes";

const data: uint8[] = [0x01, 0x00, 0x02, 0x00, 0x00, 0x00];
const slice = ByteSlice.from(data);

console.log(slice.readU16LE(0)); // 1
console.log(slice.readU32LE(2)); // 2
console.log(slice.slice(0, 2).hex()); // 0100
console.log(slice.length());     // 6
```

### Build binary data with ByteBuffer

`ByteBuffer` is a growable fluent builder. `asSlice()` returns a view without copying, and `toBytes()` copies to a new array.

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
