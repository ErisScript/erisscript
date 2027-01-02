---
title: 言語仕様・JSX（v1.3.x アーカイブ）
description: ErisScript v1.3.3 の言語仕様、型、null 安全、struct、JSX、C 相互運用（旧公式サイトアーカイブ）。
---

# 言語仕様・JSX（v1.3.x アーカイブ）

::: warning アーカイブ
v1.3.3 時点の言語仕様です。タプルと分割代入、`std:datetime` / `std:cli` / `std:log` / `std:trace` は v1.4 以降で追加されました。最新は [v1.5.x の言語仕様](../../guide/language.md) を参照してください。
:::

## 特徴

| 項目 | 内容 |
| --- | --- |
| 構文 | JavaScript そのまま。型注記は `: 型`。JSX は仮想 DOM なしでチェーンメソッドへ直接展開 |
| 型 | 静的型付け。`any` / `unknown` なし。`number` = `float64`、`int` = `int64` |
| `null` | `undefined` なし。`null` は `T?` 型と `?.` / `??` で安全に扱う |
| 値型 | `struct` は C レイアウト互換の値型（インライン格納・コピー意味論） |
| メモリ | 参照カウント＋適応的循環参照回収 |
| 並列 | `async` / `await` を複数コアで実行 |
| C 互換 | C ヘッダを直接 `import`。生ポインタと C 呼び出しは `unsafe {}` 内のみ |
| 出力 | ネイティブバイナリ / WebAssembly（`--target wasm32`） |

## 型システム

- `int64` = `int`、`float64` = `number`、`float32` = `float`、`char32` = `char`、`string`、`stringview` = `str`、`bool`
- `T[]`、`Map<K, V>`、`Set<T>`、`T?`、共用型 `A | B`、インターフェース、`struct`、クラス、ジェネリクス（単相化）
- 型エイリアスは同一型であり、混在しても変換もエラーもない

```ers
interface User { name: string, score: int }
let missing: User? = null;
console.log(missing?.name ?? "none");

let port: int? = null;
port ??= 3000;
```

### 文字列・配列の拡張（v1.3.0）

- String: `trimStart` / `trimEnd` / `repeat` / `padStart` / `padEnd` / `lastIndexOf` / `at`
- Array: `at` / `findIndex` / `reverse` / `fill` / `concat` / `isEmpty`
- `string.codePointAt`、`String.fromCodePoint`、`char32.codePoint` / `isAlphabetic` / `isAlphanumeric`

### 共用型と網羅 switch

```ers
type Shape =
  | { kind: "circle", radius: int }
  | { kind: "rect", w: int, h: int };

function describe(s: Shape): string {
  if (s.kind === "circle") {
    return "circle r=" + s.radius.toString();
  }
  return "rect " + s.w.toString() + "x" + s.h.toString();
}
```

## C 相互運用の例

```ers
import { strlen } from "c:string.h";
import { printf as cprintf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  cprintf("n=%d s=%s\n", 42, "eris");
}
```

## JSX（仮想 DOM なし・チェーンメソッドへ直接展開）

```ersx
<Window title="ErisScript" width={960} height={600}>
  <Card padding={18} bg="#162033" radius={12}>
    <Text text="Hello" fontSize={22} color="#F8FAFC" />
    <Button width={196} height={38} text="Build" bg="#F43F5E" />
  </Card>
</Window>
```

## 標準ライブラリ

v1.3.3 には 21 の標準モジュールが同梱されています（`std:fs`、`std:path`、`std:io`、`std:os`、`std:process`、`std:time`、`std:json`、`std:encoding`、`std:bytes`、`std:crypto`、`std:regex`、`std:channel`、`std:sync`、`std:ui`、`std:dom`、`std:wasm`、`std:net`、`std:http`、`std:sqlite`、`std:c`、`std:test`）。一覧は [API リファレンス](../api/index.md) を参照してください。
