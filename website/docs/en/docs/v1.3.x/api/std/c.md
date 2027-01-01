---
title: "std:c"
description: "C string boundary helpers (CString, toCString, fromCString)"
---

# std:c

<ApiModule id="c" version="v1.3.x" />

## Usage

### Owned C strings and cleanup

The `CString` returned by `toCString` is owned by the caller: release it with `.free()` exactly once. `fromCString` copies a C string without taking ownership.

```ers
import { cstrLength, fromCString, toCString } from "std:c";

const owned = toCString("hello");
console.log(cstrLength(owned.ptr)); // 5
console.log(fromCString(owned.ptr)); // hello
owned.free(); // release the owned buffer exactly once
```

### Calling the C standard library

Functions imported from `c:` headers may only be called inside `unsafe {}`. Passing an ErisScript `string` directly creates a temporary buffer valid only for that call.

```ers
import { strlen } from "c:string.h";
import { printf } from "c:stdio.h";

unsafe {
  const n = strlen("hello, libc");
  printf("len=%d\n", n);
}
```
