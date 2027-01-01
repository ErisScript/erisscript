---
title: C / Wasm interop
description: Direct C header imports, unsafe, link flags, WebAssembly (wasm32 / wasm32-wasip2), Wasm Component Model (WIT), and static/dynamic .wasm imports.
---

# C / Wasm interop

## Direct C header import

Read C headers directly with the `c:` specifier. C calls and raw pointer operations are only allowed inside `unsafe {}`.

```ers
import { strlen, strcmp } from "c:string.h";
import { getpid } from "c:unistd.h";
import { printf } from "c:stdio.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  console.log(strcmp("abc", "abd") < 0); // true
  console.log(getpid() > 0);
  printf("printf from C: n=%d s=%s f=%.1f\n", 42, "eris", 2.5);
}
```

- Link external libraries with `--link <lib>`, library search paths with `-L <dir>`, and include paths with `-I <dir>`
- `ERIS_C_INCLUDE` also adds include paths
- See `std:c` (`toCString` / `fromCString` / `cstrLength`) for string boundary helpers
- Standard modules such as `std:sqlite` wrap `c:sqlite3.h` directly

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## WebAssembly output

`--target wasm32` emits WebAssembly for browsers and Wasm runtimes.

```bash
eris build core.ers --target wasm32 --release -o core.wasm
```

See `examples/wasm_browser/` for a browser example using the `std:dom` element builder.

```ers
import { Element, div, h1, p, button } from "std:dom";

const card: Element = div()
  .id("card")
  .className("panel")
  .child(h1().text("Hello, Wasm!"))
  .child(p().text("Built with ErisScript + WebAssembly"));
console.log(card.toHtml());
```

## Wasm Component Model (WIT) / WASI Preview 2

`--target wasm32-wasip2` with `--wit` / `--world` builds Wasm Components. `eris wit` validates WIT and generates ErisScript bindings.

```bash
# Validate WIT
eris wit path/to/wit --world my-world --check

# Generate ErisScript bindings and Canonical ABI helpers
eris wit path/to/wit --world my-world -o src/wit_bindings.ers

# Build a Wasm Component
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world my-world --release -o dist/ext.wasm

# Embed custom sections (e.g. Zed api-version)
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world extension \
  --zed-api-version 0.7.0 --release -o extension.wasm
eris build app.ers --target wasm32-wasip2 --wasm-custom-section my:sec=deadbeef --release -o app.wasm
```

As a real example, the Zed extension in `editors/zed/` is built as a Wasm Component implementing the `zed:extension` WIT world.

## Loading `.wasm`

### Static import at compile time

```ers
import { add, fib } from "./math.wasm";

console.log(add(17, 25)); // 42
console.log(fib(10));
```

### Dynamic import at runtime (`std:wasm`)

Call `.wasm` modules in a sandbox with fuel (execution step) and memory limits.

```ers
import { WasmInstance } from "std:wasm";

const mod = WasmInstance.loadFile("./math.wasm");
mod.setFuel(10000);
mod.setMaxMemoryPages(1);
console.log(mod.call("add", [17, 25])); // 42
mod.writeString(0, "eris-wasm");
console.log(mod.readString(0, 9)); // eris-wasm
console.log(mod.remainingFuel() > 0);
mod.close();
```

## GUI and game libraries

- [eris-wgpu](../api/ecosystem/eris-wgpu.md) — wgpu-native (WebGPU) 2D GPU rendering
- [wgpui-kit](../api/ecosystem/wgpui-kit.md) — hybrid GPU UI toolkit
- [eriten](../api/ecosystem/eriten.md) — Ebiten v2-compatible 2D game engine

Install them with `eris install <name>`; precompiled bridges mean no C compiler is required.
