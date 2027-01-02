---
title: "std:crypto"
description: "SHA-256、HMAC-SHA256、CRC32、FNV-1a 64、定数時間比較、OS CSPRNG"
---

# std:crypto

<ApiModule id="crypto" version="v1.5.x" />

## 使い方

### ハッシュ・チェックサム・乱数

`sha256` / `hmacSha256` はバイト列を扱い、`sha256Hex` / `hmacSha256Hex` は文字列から hex を返します。`randomBytes` は OS の CSPRNG を使います。

```ers
import { crc32, fnv1a64, hmacSha256Hex, randomBytes, sha256, sha256Hex } from "std:crypto";

console.log(sha256Hex("hello")); // 2cf24dba... (64 lowercase hex chars)
console.log(sha256([104, 101, 108, 108, 111]).length); // 32
console.log(hmacSha256Hex("secret", "message"));
console.log(crc32([1, 2, 3]));
console.log(fnv1a64([1, 2, 3]));

const key = randomBytes(32);
console.log(key.length); // 32
```

### HMAC の検証（定数時間比較）

署名や MAC の比較には `constantTimeEqual` を使います。通常の `==` による比較はタイミング攻撃の材料になり得ます。

```ers
import { constantTimeEqual, hmacSha256 } from "std:crypto";
import { TextEncoder } from "std:encoding";

const enc = new TextEncoder();
const mac = hmacSha256(enc.encode("secret"), enc.encode("message"));
const expected = hmacSha256(enc.encode("secret"), enc.encode("message"));

console.log(mac.length);                     // 32
console.log(constantTimeEqual(mac, expected)); // true
console.log(constantTimeEqual(mac, enc.encode("nope"))); // false
```
