---
title: "std:path"
description: "POSIX パス文字列操作（純粋な ErisScript 実装）"
---

# std:path

<ApiModule id="path" version="v1.4.x" />

## 使い方

### パスの結合・正規化・分解

`join` はセグメントを結合し、`normalize` は `.` / `..` を解決します。`basename` / `dirname` / `extname` で要素を取り出します。

```ers
import { basename, dirname, extname, isAbsolute, join, normalize, separator } from "std:path";

const full = join("/srv/app", "data", "..", "logs", "today.log");
console.log(full);                    // /srv/app/logs/today.log
console.log(normalize("a/./b/../c")); // a/c
console.log(basename(full));          // today.log
console.log(dirname(full));           // /srv/app/logs
console.log(extname(full));           // .log
console.log(isAbsolute(full), separator); // true /
```

### 実パスの解決（canonicalize）

`canonicalize` はシンボリックリンクと相対パスを解決した絶対パスを返します。存在しないパスでは `null` になります。

```ers
import { canonicalize } from "std:path";

const resolved = canonicalize("/tmp/../tmp");
console.log(resolved);               // "/tmp" on Linux / macOS
const missing = canonicalize("/tmp/eris_missing_path_xyz");
console.log(missing === null);       // true
```
