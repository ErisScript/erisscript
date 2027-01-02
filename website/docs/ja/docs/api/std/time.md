---
title: "std:time"
description: "エポックミリ秒・スリープ・UTC カレンダー要素・ISO 8601"
---

# std:time

<ApiModule id="time" version="v1.5.x" />

## 使い方

### 現在時刻・スリープ・UTC 分解

`now()` は Unix エポックミリ秒を返します。`parts()` / `partsNow()` は UTC のカレンダー要素に分解します。タイムゾーン変換は `std:datetime` を使います。

```ers
import { now, parts, sleep, toIsoString } from "std:time";

const t = now();
console.log(toIsoString(t));        // 2026-12-31T15:00:00.000Z
const p = parts(t);
console.log(p.year, p.month, p.day, p.hour, p.minute, p.second, p.weekday);

const before = now();
sleep(10);
console.log(now() - before >= 10);  // true
```
