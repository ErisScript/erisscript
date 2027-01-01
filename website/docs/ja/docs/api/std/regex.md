---
title: "std:regex"
description: "正規表現（フラグなし・先読み/後方参照なし）"
---

# std:regex

<ApiModule id="regex" version="v1.4.x" />

## 使い方

### 基本的なマッチ・置換・分割

`new RegExp(pattern)` でコンパイルします。フラグはなく大文字小文字を区別します。`.` は改行に一致しません。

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

### キャプチャと置換の展開

`captures` は先頭が全体一致、以降がグループです（不参加は `null`、不一致は空配列）。`replace` は全一致を置換し、`$0`（全体）と `$1` / `$name` を展開します。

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
