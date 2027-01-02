---
title: "std:crypto"
description: "SHA-256, HMAC-SHA256, CRC32, FNV-1a 64, constant-time equal, OS CSPRNG"
---

# std:crypto

<ApiModule id="crypto" version="v1.5.x" />

## Usage

### Hashes, checksums, and random bytes

`sha256` / `hmacSha256` operate on bytes; `sha256Hex` / `hmacSha256Hex` take strings and return hex. `randomBytes` reads from the OS CSPRNG.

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

### Verify an HMAC with constant-time comparison

Use `constantTimeEqual` to compare MACs or signatures; ordinary `==` comparison can leak timing information.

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
