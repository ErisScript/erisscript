---
title: "std:regex"
description: "Regular expressions (no flags, no look-around/backreferences)"
---

# std:regex

<ApiModule id="regex" version="v1.4.x" />

## Usage

### Basic match, replace, and split

Compile with `new RegExp(pattern)`. There are no flags and matching is case-sensitive; `.` does not match a newline.

```ers
import { RegExp, testRegex } from "std:regex";

const ident = new RegExp("^[a-z]+[0-9]+$");
console.log(ident.test("abc123")); // true
console.log(ident.test("ABC"));    // false

const num = new RegExp("[0-9]+");
console.log(num.match("id=42"));        // 42
console.log(num.replace("a1b22", "N")); // aNbN
console.log(num.split("a1b22c"));       // ["a","b","","c"]

console.log(testRegex("colou?r", "color")); // true
```

### Captures and replacement expansion

`captures` returns the whole match first, then groups (`null` for non-participating groups, empty array for no match). `replace` replaces all matches and expands `$0` (whole), `$1`, and `$name`.

```ers
import { RegExp } from "std:regex";

const date = new RegExp("^(\\d+)-(\\d+)$");
console.log(date.match("123-45"));     // 123-45
console.log(date.match("nope"));       // null

const caps = date.captures("123-45");
console.log(caps.length, caps[0], caps[1], caps[2]); // 3 123-45 123 45
console.log(date.captures("nope").length);           // 0

const pair = new RegExp("(\\w+)@(\\w+)");
console.log(pair.replace("user@host", "$2/$1")); // host/user

// Whole-match substitution uses $0:
console.log(new RegExp("\\d+").replace("a1b22", "[$0]")); // a[1]b[22]
```
