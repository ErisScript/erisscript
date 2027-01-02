---
title: "std:path"
description: "POSIX path string helpers (pure ErisScript)"
---

# std:path

<ApiModule id="path" version="v1.5.x" />

## Usage

### Join, normalize, and split paths

`join` combines segments and `normalize` resolves `.` / `..`. Use `basename` / `dirname` / `extname` to extract parts.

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

### Resolve canonical paths

`canonicalize` resolves symlinks and relative segments to an absolute path. Returns `null` when the path does not exist.

```ers
import { canonicalize } from "std:path";

const resolved = canonicalize("/tmp/../tmp");
console.log(resolved);               // "/tmp" on Linux / macOS
const missing = canonicalize("/tmp/eris_missing_path_xyz");
console.log(missing === null);       // true
```
