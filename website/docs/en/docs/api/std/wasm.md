---
title: "std:wasm"
description: "Sandboxed .wasm loader with fuel/memory limits and string marshaling"
---

# std:wasm

<ApiModule id="wasm" version="v1.4.x" />

## Usage

### Call .wasm with fuel and memory limits

Create an instance with `WasmInstance.loadFile` / `loadBytes`. `setFuel` caps execution steps and `setMaxMemoryPages` caps linear memory. Release with `close()`.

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

### Static import at compile time

Importing a `.wasm` file directly (`import { add } from "./math.wasm"`) exposes its exported functions as typed functions.

```ers
// A .wasm file can be imported statically with compile-time typed bindings.
import { add, fib } from "./math.wasm";

console.log(add(17, 25)); // 42
console.log(fib(10));     // 55
```
