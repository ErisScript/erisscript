---
title: "std:io"
description: "標準入出力の基本操作"
---

# std:io

<ApiModule id="io" version="v1.3.x" />

## 使い方

### 標準入力の行単位処理

`readLineSync` は改行を除いた 1 行を返し、EOF では `null` を返します。`writeStdout` / `writeStderr` は改行を付けずにそのまま出力します。

```ers
import { readLineSync, readStdinSync, writeStderr, writeStdout } from "std:io";

let line = readLineSync();
while (line !== null) {
  writeStdout("line: " + line + "\n");
  line = readLineSync();
}
writeStderr("done\n");

// Or read the whole of stdin at once:
// const all = readStdinSync();
```
