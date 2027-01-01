---
title: C / Wasm interop (v1.3.x archive)
description: ErisScript v1.3.3 C header imports, wgpu-native, and WebAssembly output (previous website archive).
---

# C / Wasm interop (v1.3.x archive)

::: warning Archived
This documents v1.3.3. The Wasm Component Model (WIT / wasm32-wasip2) was added in v1.4. See [v1.4.x interop](../../guide/interop.md) for the latest.
:::

## Direct C header import

```ers
import { strlen, strcmp } from "c:string.h";
import { wgpuGetVersion } from "c:webgpu/wgpu.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  console.log(strcmp("a", "b") < 0);  // true
}
```

::: tip
All C function calls and raw pointer operations are strictly scoped to `unsafe {}` blocks. Large C headers like `c:webgpu/wgpu.h` work out of the box.
:::

## WebAssembly output

```bash
eris build app.ers --target wasm32 --release -o app.wasm
```

## Loading `.wasm`

```ers
import { add, fib } from "./math.wasm";
import { WasmInstance } from "std:wasm";

console.log("static add:", add(17, 25));
const inst = WasmInstance.loadFile("./math.wasm");
console.log("dynamic sum_loop:", inst.call("sum_loop", [100]));
inst.close();
```

## GUI and game libraries

- [eris-wgpu](../api/ecosystem/eris-wgpu.md) — wgpu-native 2D GPU rendering
- [wgpui-kit](../api/ecosystem/wgpui-kit.md) — GPU UI toolkit
- [eriten](../api/ecosystem/eriten.md) — Ebiten v2-compatible 2D game engine
