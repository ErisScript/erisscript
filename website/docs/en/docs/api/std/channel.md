---
title: "std:channel"
description: "Channels for async task communication"
---

# std:channel

<ApiModule id="channel" version="v1.5.x" />

## Usage

### Fan-out jobs to workers

`Channel<T>` is a built-in unbounded FIFO queue like Map. `await receive()` resolves to the next value, or `null` once closed and drained. Sending on a closed channel throws.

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
