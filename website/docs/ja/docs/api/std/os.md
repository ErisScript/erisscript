---
title: "std:os"
description: "プラットフォーム・アーキテクチャ・ホーム/一時ディレクトリ・CPU 数"
---

# std:os

<ApiModule id="os" version="v1.4.x" />

## 使い方

### プラットフォーム情報の取得

`platform()` は `"linux"` / `"darwin"` / `"win32"`、`arch()` は `"x64"` / `"arm64"` などを返します。`homeDir()` は取得できない場合 `null` です。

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
