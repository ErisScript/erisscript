---
title: "std:io"
description: "Standard input/output basics"
---

# std:io

<ApiModule id="io" version="v1.3.x" />

## Usage

### Line-by-line stdin

`readLineSync` returns one line without the terminator, or `null` at EOF. `writeStdout` / `writeStderr` write text without adding a newline.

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
