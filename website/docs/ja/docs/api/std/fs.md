---
title: "std:fs"
description: "同期 UTF-8 ファイルシステム操作"
---

# std:fs

<ApiModule id="fs" version="v1.4.x" />

## 使い方

### テキストの書き込み・読み込み・ディレクトリ操作

`writeFileSync` は上書き、`appendFileSync` は追記です。`mkdirSync` は親も作成し、既に存在しても成功します。`readdirSync` はソート済みのエントリ名を返します。

```ers
import {
  appendFileSync, copyFileSync, existsSync, mkdirSync, readdirSync,
  readFileSync, removeDirSync, removeSync, renameSync, statSync, writeFileSync,
} from "std:fs";

const dir = "/tmp/eris_fs_demo";
mkdirSync(dir);
const a = dir + "/a.txt";

writeFileSync(a, "hello\n");
appendFileSync(a, "world\n");
console.log(readFileSync(a));          // hello\nworld\n
console.log(existsSync(a));            // true
console.log(statSync(a).size);         // 12

copyFileSync(a, dir + "/b.txt");
renameSync(dir + "/b.txt", dir + "/c.txt");
console.log(readdirSync(dir));         // ["a.txt", "c.txt"]

removeSync(dir + "/c.txt");
removeSync(a);
removeDirSync(dir);
```

### バイナリファイルの読み書き

`readFileBytes` / `writeFileBytes` は `uint8[]` をそのまま読み書きします。テキスト系 API と違い UTF-8 検証は行いません。

```ers
import { readFileBytes, writeFileBytes } from "std:fs";
import { toHex } from "std:bytes";

const path = "/tmp/eris_bytes.bin";
writeFileBytes(path, [0xde, 0xad, 0xbe, 0xef]);
const data = readFileBytes(path);
console.log(data.length);   // 4
console.log(toHex(data));   // deadbeef
```

### エラー処理

存在しないファイルの読み込みなどは、パスと OS エラーを含む捕捉可能な `Error` を投げます。

```ers
import { readFileSync } from "std:fs";

try {
  readFileSync("/tmp/eris_does_not_exist.txt");
} catch (e) {
  console.log(e.message);
}
```
