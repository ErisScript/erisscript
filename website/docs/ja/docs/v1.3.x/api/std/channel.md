---
title: "std:channel"
description: "async タスク間通信用チャネル"
---

# std:channel

<ApiModule id="channel" version="v1.3.x" />

## 使い方

### ワーカー間のジョブ配信

`Channel<T>` は Map 同様の組み込み型で、境界なしの FIFO キューです。`await receive()` はキューの値か、クローズ済みで空なら `null` を返します。クローズ後の `send` は `Error` を投げます。

```ers
import { channel } from "std:channel";

const jobs = channel<int>();

async function worker(): Promise<int> {
  let total = 0;
  while (true) {
    const job = await jobs.receive();
    if (job === null) {
      break;
    }
    total += job;
  }
  return total;
}

const tasks: Promise<int>[] = [worker(), worker()];
for (let i = 1; i <= 10; i++) {
  jobs.send(i);
}
jobs.close();

const results = await Promise.all(tasks);
console.log(results[0] + results[1]); // 55
```
