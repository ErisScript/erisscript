---
title: C / Wasm 相互運用（v1.3.x アーカイブ）
description: ErisScript v1.3.3 の C ヘッダ import、wgpu-native、WebAssembly 出力（旧公式サイトアーカイブ）。
---

# C / Wasm 相互運用（v1.3.x アーカイブ）

::: warning アーカイブ
v1.3.3 時点の内容です。Wasm Component Model（WIT / wasm32-wasip2）は v1.4 以降で追加されました。最新は [v1.5.x の相互運用](../../guide/interop.md) を参照してください。
:::

## C ヘッダの直接 import

```ers
import { strlen, strcmp } from "c:string.h";
import { wgpuGetVersion } from "c:webgpu/wgpu.h";

unsafe {
  console.log(strlen("hello, libc")); // 11
  console.log(strcmp("a", "b") < 0);  // true
}
```

::: tip
C 関数呼び出し・生ポインタ操作はすべて `unsafe {}` ブロック内でのみ許可されます。`c:webgpu/wgpu.h` のような大規模 C API もそのまま読み込めます。
:::

## WebAssembly 出力

```bash
eris build app.ers --target wasm32 --release -o app.wasm
```

## `.wasm` の読み込み

```ers
import { add, fib } from "./math.wasm";
import { WasmInstance } from "std:wasm";

console.log("static add:", add(17, 25));
const inst = WasmInstance.loadFile("./math.wasm");
console.log("dynamic sum_loop:", inst.call("sum_loop", [100]));
inst.close();
```

## GUI・ゲームライブラリ

- [eris-wgpu](../api/ecosystem/eris-wgpu.md) — wgpu-native 2D GPU 描画
- [wgpui-kit](../api/ecosystem/wgpui-kit.md) — GPU UI ツールキット
- [eriten](../api/ecosystem/eriten.md) — Ebiten v2 互換 2D ゲームエンジン
