---
title: C / Wasm 相互運用
description: C ヘッダの直接 import、unsafe、リンクフラグ、WebAssembly（wasm32 / wasm32-wasip2）、Wasm Component Model（WIT）、.wasm の静的・動的インポート。
---

# C / Wasm 相互運用

## C ヘッダの直接 import

`c:` 指定子で C ヘッダを直接読み込みます。関数呼び出しや生ポインタ操作は `unsafe {}` 内でのみ許可されます。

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

- 外部ライブラリは `--link <lib>`、ライブラリ検索パスは `-L <dir>`、インクルードパスは `-I <dir>` で指定します
- `ERIS_C_INCLUDE` 環境変数でも追加インクルードパスを指定できます
- 文字列境界ヘルパーは `std:c`（`toCString` / `fromCString` / `cstrLength`）を参照してください
- `std:sqlite` のように `c:sqlite3.h` を直接利用する標準モジュールもあります

```bash
eris build examples/sdl_window.ers --release --link SDL2 -o sdl_window
```

## WebAssembly 出力

`--target wasm32` でブラウザ / Wasm ランタイム向けの WebAssembly を出力できます。

```bash
eris build core.ers --target wasm32 --release -o core.wasm
```

ブラウザでの例は `examples/wasm_browser/` にあります。`std:dom` の要素ビルダーで HTML ツリーを構築できます。

```ers
import { Element, div, h1, p, button } from "std:dom";

const card: Element = div()
  .id("card")
  .className("panel")
  .child(h1().text("Hello, Wasm!"))
  .child(p().text("Built with ErisScript + WebAssembly"));
console.log(card.toHtml());
```

## Wasm Component Model（WIT）/ WASI Preview 2

`--target wasm32-wasip2` と `--wit` / `--world` で Wasm Component をビルドできます。`eris wit` は WIT の検証と ErisScript バインディング生成を行います。

```bash
# WIT の検証
eris wit path/to/wit --world my-world --check

# ErisScript バインディングと Canonical ABI ヘルパーの生成
eris wit path/to/wit --world my-world -o src/wit_bindings.ers

# Wasm Component のビルド
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world my-world --release -o dist/ext.wasm

# カスタムセクション（例: Zed の api-version）の埋め込み
eris build src/lib.ers --target wasm32-wasip2 --wit path/to/wit --world extension \
  --zed-api-version 0.7.0 --release -o extension.wasm
eris build app.ers --target wasm32-wasip2 --wasm-custom-section my:sec=deadbeef --release -o app.wasm
```

実例として `editors/zed/` の Zed 拡張は、`zed:extension` WIT ワールドを実装した Wasm Component としてビルドされています。

## `.wasm` の読み込み

### コンパイル時の静的インポート

```ers
import { add, fib } from "./math.wasm";

console.log(add(17, 25)); // 42
console.log(fib(10));
```

### 実行時の動的インポート（`std:wasm`）

fuel（実行ステップ上限）とメモリ上限を設定したサンドボックスで `.wasm` を呼び出せます。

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

## GUI・ゲームライブラリ

- [eris-wgpu](../api/ecosystem/eris-wgpu.md) — wgpu-native (WebGPU) 2D GPU 描画
- [wgpui-kit](../api/ecosystem/wgpui-kit.md) — ハイブリッド GPU UI ツールキット
- [eriten](../api/ecosystem/eriten.md) — Ebiten v2 互換 2D ゲームエンジン

いずれも `eris install <name>` で導入でき、事前コンパイル済みブリッジにより C コンパイラ不要で利用できます。
