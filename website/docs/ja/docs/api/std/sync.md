---
title: "std:sync"
description: "Mutex、RwLock、CancelSource/CancelToken、TaskGroup、atomic 値（独自構文なし）"
---

# std:sync

<ApiModule id="sync" version="v1.4.x" />

## 使い方

### Mutex で共有状態を保護する

`Mutex<T>` は `get` / `set` / `update` / `withLock` をロック下で実行します。コールバックで更新する `update` を使うと、読み取りと書き込みの間の競合を避けられます。

```ers
import { Mutex } from "std:sync";

const counter = new Mutex<int>(0);

async function worker(steps: int): Promise<void> {
  for (let i = 0; i < steps; i++) {
    counter.update((v: int): int => v + 1);
  }
}

await Promise.all([worker(1000), worker(1000)]);
console.log(counter.get()); // 2000
counter.close();
```

### AtomicInt・Once・WaitGroup

`AtomicInt` は `add` / `sub` が更新後の値を返し、`compareAndSwap(expected, desired)` は成功時に `true` を返します。`Once.call` は最初の 1 回だけコールバックを実行します。

```ers
import { AtomicInt, Once, WaitGroup } from "std:sync";

const counter = new AtomicInt(0);
console.log(counter.add(5));                 // 5
console.log(counter.sub(2));                 // 3
console.log(counter.compareAndSwap(3, 10));  // true
console.log(counter.load());                 // 10
counter.close();

const once = new Once();
let ran = 0;
console.log(once.call(() => { ran++; })); // true
console.log(once.call(() => { ran++; })); // false
console.log(ran);                         // 1
once.close();

const wg = new WaitGroup();
wg.add(2);
wg.done();
console.log(wg.pending()); // 1
wg.done();
console.log(wg.isDone());  // true
wg.close();
```

### TaskGroup とキャンセルトークン

`TaskGroup<T>` はタスクを集約し、`awaitAll()` でまとめて待機します。`token()` をタスクへ渡して `isCancelled()` / `throwIfCancelled()` で協調的なキャンセルを行えます。

```ers
import { CancelSource, TaskGroup } from "std:sync";

async function job(n: int): Promise<int> {
  return n * 2;
}

const group = new TaskGroup<int>();
console.log(group.token().isCancelled()); // false
group.add(job(21));
group.add(job(1));
const results = await group.awaitAll();
console.log(results[0], results[1]); // 42 2
group.cancel();
console.log(group.token().isCancelled()); // true
group.close();

const src = new CancelSource();
const token = src.token();
src.cancel();
console.log(token.isCancelled()); // true
try {
  token.throwIfCancelled();
} catch (e) {
  console.log(e.message);         // task cancelled
}
src.close();
```
