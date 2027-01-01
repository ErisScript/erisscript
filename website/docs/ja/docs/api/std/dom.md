---
title: "std:dom"
description: "wasm32 向け軽量 HTML / DOM ビルダー"
---

# std:dom

<ApiModule id="dom" version="v1.4.x" />

## 使い方

### HTML 要素ツリーの構築

`std:dom` の `div()` / `h1()` などはチェーンメソッドで属性と子要素を設定できます。`toHtml` で HTML 文字列化でき、wasm32 ターゲットのブラウザコードから利用します。

```ers
import { Element, button, div, h1, p, toHtml } from "std:dom";

function page(title: string): Element {
  return div()
    .id("app")
    .child(h1().text(title))
    .child(p().text("Built with ErisScript"))
    .child(button().attr("type", "button").text("Click"));
}

console.log(toHtml(page("Hello")));
```
