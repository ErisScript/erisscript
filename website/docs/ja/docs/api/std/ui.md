---
title: "std:ui"
description: "外部レンダラ非依存のゼロ VDOM Signal と JSX 対応 UiNode"
---

# std:ui

<ApiModule id="ui" version="v1.5.x" />

## 使い方

### Signal・computed・batch

`signal<T>(initial)` がリアクティブな値を作り、`computed(fn)` が派生シグナルを作ります。`batch(() => { ... })` は複数更新の通知をまとめます。`onSignal` は購読時に現在値で即時通知します。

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

### JSX とチェーンメソッドは同じツリーになる

JSX は仮想 DOM を作らず、そのまま `Column().child(...)` などのチェーンメソッド呼び出しへ展開されます。`renderToString` / `toDebugString` は同じ文字列を返します。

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

### レイアウト計算（computeLayout）

`computeLayout(root, x, y, w, h)` は Flex レイアウトを計算し、描画用の `LayoutRect[]` を返します。外部レンダラ（eris-wgpu など）はこの矩形を受け取って描画します。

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
