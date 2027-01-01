---
title: "std:dom"
description: "Lightweight HTML/DOM builder for wasm32"
---

# std:dom

<ApiModule id="dom" version="v1.3.x" />

## Usage

### Build an HTML element tree

`div()` / `h1()` and friends build HTML elements with chained attribute/child calls. `toHtml` serializes the tree; use it from wasm32 browser code.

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
