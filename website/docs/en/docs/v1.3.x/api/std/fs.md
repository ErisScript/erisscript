---
title: "std:fs"
description: "Synchronous UTF-8 file system operations"
---

# std:fs

<ApiModule id="fs" version="v1.3.x" />

## Usage

### Write, read, and manage files

`writeFileSync` overwrites and `appendFileSync` appends. `mkdirSync` creates parents and succeeds if the directory already exists. `readdirSync` returns sorted entry names.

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

### Read and write binary files

`readFileBytes` / `writeFileBytes` read and write raw `uint8[]` data without UTF-8 validation.

```ers
import { readFileBytes, writeFileBytes } from "std:fs";
import { toHex } from "std:bytes";

const path = "/tmp/eris_bytes.bin";
writeFileBytes(path, [0xde, 0xad, 0xbe, 0xef]);
const data = readFileBytes(path);
console.log(data.length);   // 4
console.log(toHex(data));   // deadbeef
```

### Handling errors

Failures such as reading a missing file throw a catchable `Error` naming the path and OS error.

```ers
import { readFileSync } from "std:fs";

try {
  readFileSync("/tmp/eris_does_not_exist.txt");
} catch (e) {
  console.log(e.message);
}
```
