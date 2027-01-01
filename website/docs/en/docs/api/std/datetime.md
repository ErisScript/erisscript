---
title: "std:datetime"
description: "Time zones (bundled rules), ISO 8601, durations, date arithmetic"
---

# std:datetime

<ApiModule id="datetime" version="v1.4.x" />

## Usage

### Time zones and ISO 8601 formatting

Look up a bundled zone with `zone(name)` and convert with `toLocal`. `formatIso` renders an ISO 8601 string with offset.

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

### Local wall time to epoch milliseconds

`fromLocal` converts a wall-clock time in a zone to UTC epoch milliseconds. `offsetAt` reports the offset and DST state at that instant.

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

### Parsing ISO 8601 dates and durations

`parseIso` accepts `Z` / `±HH:MM` / `±HHMM` offsets and fractional seconds. `parseDurationMs` / `formatDurationMs` handle fixed-length ISO 8601 durations (no years or calendar months).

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

### Date arithmetic

`addDays` / `addMonths` return `DateParts`; `addMonths` clamps the day to the end of the month.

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
