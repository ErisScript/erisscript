---
title: "std:c"
description: "C 文字列境界ヘルパー（CString / toCString / fromCString）"
---

# std:c

<ApiModule id="c" version="v1.3.x" />

## 使い方

### 所有権付き C 文字列の作成と解放

`toCString` が返す `CString` は呼び出し側が所有します。`.free()` をちょうど 1 回呼んで解放します。`fromCString` は C 文字列をコピーするだけで所有権を取りません。

```ers
import { cstrLength, fromCString, toCString } from "std:c";

const owned = toCString("hello");
console.log(cstrLength(owned.ptr)); // 5
console.log(fromCString(owned.ptr)); // hello
owned.free(); // release the owned buffer exactly once
```

### C 標準ライブラリの呼び出し

`c:` ヘッダを import した関数は `unsafe {}` 内でのみ呼び出せます。ErisScript の `string` を直接渡すと、その呼び出し中だけ有効な一時バッファになります。

```ers
import { strlen } from "c:string.h";
import { printf } from "c:stdio.h";

unsafe {
  const n = strlen("hello, libc");
  printf("len=%d\n", n);
}
```
