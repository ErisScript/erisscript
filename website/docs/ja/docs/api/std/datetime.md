---
title: "std:datetime"
description: "タイムゾーン（同梱ルール）、ISO 8601、期間、日付演算"
---

# std:datetime

<ApiModule id="datetime" version="v1.4.x" />

## 使い方

### ゾーン変換と ISO 8601 整形

`zone(name)` で同梱ゾーンを取得し、`toLocal` でローカル日時へ変換します。`formatIso` はオフセット付きの ISO 8601 文字列を返します。

```ers
import { formatIso, parseIso, toLocal, zone, zoneNames } from "std:datetime";

const tokyo = zone("Asia/Tokyo");
const berlin = zone("Europe/Berlin");
const t = parseIso("2026-12-31T15:00:00Z");

const jp = toLocal(tokyo, t);
console.log(jp.year, jp.month, jp.day, jp.hour, jp.abbrev); // 2027 1 1 0 JST
console.log(formatIso(t, berlin));                         // 2026-12-31T16:00:00.000+01:00
console.log(zoneNames().length);                           // 12
```

### ローカル日時からエポックミリ秒へ

`fromLocal` は指定ゾーンの壁時計時刻を UTC エポックミリ秒へ変換します。`offsetAt` でその時点のオフセットと DST 状態を確認できます。

```ers
import { fromLocal, offsetAt, toLocal, zone } from "std:datetime";

const ny = zone("America/New_York");

// 2025-07-15 12:00 local time in New York -> UTC epoch milliseconds
const ms = fromLocal(ny, 2025, 7, 15, 12, 0, 0, 0);
const back = toLocal(ny, ms);
console.log(back.year, back.month, back.day, back.hour, back.abbrev); // 2025 7 15 12 EDT

const off = offsetAt(ny, ms);
console.log(off.offsetMin, off.isDst, off.abbrev); // -240 true EDT
```

### ISO 8601 と期間のパース

`parseIso` は `Z` / `±HH:MM` / `±HHMM` と小数秒を解釈します。`parseDurationMs` / `formatDurationMs` は固定長単位の ISO 8601 期間を扱います（年・暦月は不可）。

```ers
import { formatDurationMs, formatIso, parseDurationMs, parseIso, zone } from "std:datetime";

const ms = parseIso("2025-12-26T17:00:00+09:00");
console.log(ms);                                          // 1766736000000
console.log(formatIso(ms, zone("Asia/Tokyo")));           // 2025-12-26T17:00:00.000+09:00
console.log(formatIso(ms, zone("UTC")));                  // 2025-12-26T08:00:00.000Z

const dur = parseDurationMs("P1DT2H3M4.5S");
console.log(dur);                                         // 93784500
console.log(formatDurationMs(dur));                       // P1DT2H3M4.5S
```

### 日付演算

`addDays` / `addMonths` は `DateParts` を返します。`addMonths` は日を月末にクランプします。

```ers
import { addDays, addMonths, daysBetween, daysInMonth, isLeapYear, weekdayOf } from "std:datetime";

console.log(isLeapYear(2024), isLeapYear(2025)); // true false
console.log(daysInMonth(2025, 2));               // 28

const next = addDays(2025, 12, 31, 1);
console.log(next.year, next.month, next.day);    // 2026 1 1

const clamped = addMonths(2025, 1, 31, 1);
console.log(clamped.year, clamped.month, clamped.day); // 2025 2 28

console.log(daysBetween({ year: 2025, month: 1, day: 1 }, { year: 2026, month: 1, day: 1 })); // 365
console.log(weekdayOf(2025, 12, 26));            // 5 (Friday)
```
