---
title: "std:ui"
description: "Decoupled zero-VDOM reactive Signal and fluent JSX UiNode tree builders"
---

# std:ui

<ApiModule id="ui" version="v1.4.x" />

## Usage

### Signals, computed values, and batching

`signal<T>(initial)` creates reactive state and `computed(fn)` derives a signal. `batch(() => { ... })` coalesces notifications; `onSignal` subscribes and emits the current value immediately.

```ers
import { batch, computed, onSignal, signal } from "std:ui";

const count = signal<int>(1);
const doubled = computed(() => count.get() * 2);

onSignal<int>(count, (v: int): void => {
  console.log("count:", v);
});

batch(() => {
  count.set(2);
  count.set(3);
});
console.log("doubled:", doubled.get()); // 6
```

### JSX and chained methods build the same tree

JSX does not build a virtual DOM: it lowers directly to chained calls such as `Column().child(...)`. Both forms render the same string with `renderToString` / `toDebugString`.

```ers
import { Button, Column, Label, UiNode, renderToString } from "std:ui";

const jsxTree: UiNode = (
  <Column padding={8} gap={4}>
    <Label text="Hello" />
    <Button text="Click" />
  </Column>
);

const chainTree: UiNode = Column()
  .padding(8)
  .gap(4)
  .child(Label().text("Hello"))
  .child(Button().text("Click"));

console.log(jsxTree.nodeCount());   // 3
console.log(renderToString(jsxTree) === renderToString(chainTree)); // true
console.log(jsxTree.toDebugString());
```

### Compute layout rectangles

`computeLayout(root, x, y, w, h)` computes flex layout and returns `LayoutRect[]` for a render backend such as eris-wgpu.

```ers
import { Box, Column, Label, Row, Window, computeLayout } from "std:ui";

const tree = Window()
  .width(300).height(120)
  .child(
    Row().height(40).gap(10)
      .child(Box().width(100))
      .child(Box())
  )
  .child(Label().text("status: ok"));

const rects = computeLayout(tree, 0.0, 0.0, 300.0, 120.0);
for (const rect of rects) {
  console.log(rect.kind, rect.x, rect.y, rect.w, rect.h);
}
```
