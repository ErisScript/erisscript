---
title: "std:os"
description: "Platform, architecture, home/tmp directories, CPU count"
---

# std:os

<ApiModule id="os" version="v1.5.x" />

## Usage

### Query platform information

`platform()` returns `"linux"` / `"darwin"` / `"win32"`; `arch()` returns `"x64"` / `"arm64"`, etc. `homeDir()` returns `null` when unavailable.

```ers
import { arch, cpuCount, homeDir, platform, tmpDir } from "std:os";

console.log(platform(), arch());   // linux x64
console.log(cpuCount());
console.log(tmpDir());             // /tmp
const home = homeDir();
if (home !== null) {
  console.log(home);
}
```
