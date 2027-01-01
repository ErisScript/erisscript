---
title: "std:process"
description: "コマンドライン引数・環境変数・カレントディレクトリ・終了・PID・外部プロセス"
---

# std:process

<ApiModule id="process" version="v1.3.x" />

## 使い方

### 引数・環境変数・終了コード

`args` にはプログラム名以降の引数が入ります（`eris run app.ers a b` で `["a", "b"]`）。`env(name)` は未設定なら `null` なので、`envOr` でデフォルトを指定できます。

```ers
import { args, cwd, env, envOr, exit, pid } from "std:process";

console.log("args:", args.length);
for (const a of args) {
  console.log(" ", a);
}
console.log("cwd:", cwd());
console.log("pid:", pid());
console.log("home:", envOr("HOME", "(unset)"));
if (env("ERIS_DEMO_EXIT") !== null) {
  exit(2);
}
```

### 外部コマンドの実行

`spawnSync` は stdout/stderr を文字列で受け取ります。`runSync` は標準出力を継承して終了コードだけを返します。

```ers
import { runSync, spawnSync } from "std:process";

const res = spawnSync("echo", ["hello", "from", "child"]);
console.log(res.status);   // 0
console.log(res.stdout);   // hello from child

const code = runSync("true", []);
console.log(code);         // 0
```
