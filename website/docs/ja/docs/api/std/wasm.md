---
title: "std:wasm"
description: "fuel・メモリ上限および文字列マーシャリング付き .wasm サンドボックス実行"
---

# std:wasm

<ApiModule id="wasm" version="v1.5.x" />

## 使い方

### fuel とメモリ上限付きで .wasm を呼び出す

`WasmInstance.loadFile` / `loadBytes` でインスタンスを作成します。`setFuel` は実行ステップ上限、`setMaxMemoryPages` は線形メモリの上限です。使い終わったら `close()` で解放します。

```ers
import { WasmInstance } from "std:wasm";

const mod = WasmInstance.loadFile("./math.wasm");
try {
  mod.setFuel(10000);
  mod.setMaxMemoryPages(1);

  console.log(mod.call("add", [17, 25])); // 42
  mod.memoryWrite(0, [65, 66, 67]);
  console.log(mod.memoryRead(0, 3));      // [65, 66, 67]
  mod.writeString(0, "eris");
  console.log(mod.readString(0, 4));      // eris
  console.log(mod.remainingFuel() > 0);   // true
} finally {
  mod.close();
}
```

### コンパイル時の静的インポート

`import { add } from "./math.wasm"` のように `.wasm` を直接 import すると、エクスポート関数が型付きの通常関数として使えます。

```ers
// A .wasm file can be imported statically with compile-time typed bindings.
import { add, fib } from "./math.wasm";

console.log(add(17, 25)); // 42
console.log(fib(10));     // 55
```
