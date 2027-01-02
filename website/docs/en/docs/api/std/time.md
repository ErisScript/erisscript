---
title: "std:time"
description: "Epoch milliseconds, sleep, UTC calendar parts, ISO 8601"
---

# std:time

<ApiModule id="time" version="v1.5.x" />

## Usage

### Clock, sleep, and UTC parts

`now()` returns Unix epoch milliseconds. `parts()` / `partsNow()` decompose into UTC calendar fields. Use `std:datetime` for time zones.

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
